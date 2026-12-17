// What the gateway does for a PRIVATE request: it passes bytes on. The consumer's own program, private.mjs, talks TLS 1.3 to the
// provider's or the verifier's process, whose certificate is signed by the address that the consumer pinned. Nothing here can
// open it: docs/architecture/GATEWAY_CONFIDENTIAL_COMPUTE.md
//
// The gateway still decides who may connect, where, how often and for how long. It sees that, and the number of bytes.
import { connect } from "node:net";

const TUNNELS = 16, TUNNELS_PER_USER = 4; // at once
const IDLE_MS = 900_000; // a verifier computes without a word
const LIFETIME_MS = 1_800_000;
const BYTES = 16 * 1024 * 1024; // each way
const IDENTITY_BYTES = 16 * 1024;

/** The name in a service's certificate: crates/mbongo-compute/src/private_transport.rs */
export const serverName = (role, address) => `${address.replace(/^0x/, "").slice(0, 32)}.${role}.mbongo.internal`;
const NAME = /^[0-9a-f]{32}\.(provider|verifier)\.mbongo\.internal$/;

export function createRelay({ pool, verifier, users }) {
  const open = new Map(); // user → tunnels open now
  const total = () => [...open.values()].reduce((a, b) => a + b, 0);

  /** The plain address of a service that this user may reach, or null. Only what the operator registered exists here. */
  async function find(user, name) {
    const role = NAME.exec(name)?.[1];
    if (role === "provider") return pool.permitted(user, name);
    const chosen = role === "verifier" ? verifier() : null;
    return chosen && serverName("verifier", chosen.address) === name ? chosen.url : null;
  }

  async function statement(url) {
    try {
      const answer = await fetch(`${url}/v1/encryption-identity`, { signal: AbortSignal.timeout(3000), redirect: "error" });
      const text = await answer.text();
      if (!answer.ok || text.length > IDENTITY_BYTES) return null;
      const { identity, signature, port } = JSON.parse(text);
      return typeof identity === "string" && typeof signature === "string" && Number.isInteger(port) && port > 0 && port < 65536 ? { identity, signature, port } : null;
    } catch { return null; }
  }

  /** What the service signed about its channel, as it signed it. The consumer checks it; a change here would be refused there. */
  async function identity(user, name) {
    const url = await find(user, name);
    const said = url && await statement(url);
    return said ? { identity: said.identity, signature: said.signature } : null;
  }

  async function tunnel(req, socket, head) {
    const refuse = (status, reason) => { socket.end(`HTTP/1.1 ${status} ${reason}\r\nconnection: close\r\ncontent-length: 0\r\n\r\n`); };
    const key = /^Bearer (\S+)$/.exec(req.headers["proxy-authorization"] ?? "")?.[1];
    const user = key && users.find(key);
    if (!user) return refuse(407, "Proxy Authentication Required");
    const name = /^([a-z0-9.]+):443$/.exec(req.url)?.[1] ?? "";
    const url = await find(user, name);
    const said = url && await statement(url);
    if (!said) return refuse(404, "Not Found");
    const mine = open.get(user.name) ?? 0;
    if (mine >= TUNNELS_PER_USER || total() >= TUNNELS) return refuse(429, "Too Many Requests");
    // A verification is not counted, as on the page.
    if (name.includes(".provider.") && !users.take(user)) return refuse(429, "Too Many Requests");
    if (socket.destroyed) return;

    open.set(user.name, mine + 1);
    const service = connect({ host: new URL(url).hostname.replace(/[[\]]/g, ""), port: said.port });
    let ended = false;
    const end = () => {
      if (ended) return;
      ended = true;
      clearTimeout(life);
      open.set(user.name, open.get(user.name) - 1);
      socket.destroy();
      service.destroy();
    };
    const life = setTimeout(end, LIFETIME_MS);
    life.unref();
    for (const s of [socket, service]) {
      s.setTimeout(IDLE_MS, end);
      s.on("error", end).on("close", end);
      let bytes = 0;
      s.on("data", (chunk) => { bytes += chunk.length; if (bytes > BYTES) end(); });
    }
    service.on("connect", () => {
      socket.write("HTTP/1.1 200 Connection Established\r\n\r\n");
      if (head.length > 0) service.write(head);
      socket.pipe(service).pipe(socket);
    });
  }

  return {
    identity,
    tunnel: (req, socket, head) => {
      socket.on("error", () => socket.destroy());
      tunnel(req, socket, head).catch(() => socket.destroy());
    },
  };
}
