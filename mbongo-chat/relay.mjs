// What the gateway does for a PRIVATE request: it passes bytes on. The consumer's own program, private.mjs, talks TLS 1.3 to the
// provider's or the verifier's process, whose certificate is signed by the address that the consumer pinned. Nothing here can
// open it: docs/architecture/GATEWAY_CONFIDENTIAL_COMPUTE.md
//
// The gateway still decides who may connect, where, how often and for how long. It sees that, and the number of bytes.
// Where a tunnel leads is the address that the OPERATOR registered for that service (`private_url`, set with admin.mjs), never one
// that the service or anybody else names.
import { connect } from "node:net";

const TUNNELS = 16, TUNNELS_PER_USER = 4; // at once
const VERIFIER_TUNNELS = 4; // of those, to the verifier: they are not counted in a day's requests, so they may not fill the rest
const IDLE_MS = 900_000; // a verifier computes without a word
const LIFETIME_MS = 1_800_000;
const BYTES = 16 * 1024 * 1024; // each way
const IDENTITY_BYTES = 16 * 1024;

/** The name in a service's certificate: crates/mbongo-compute/src/private_transport.rs */
export const serverName = (role, address) => `${address.replace(/^0x/, "").slice(0, 32)}.${role}.mbongo.internal`;
const NAME = /^[0-9a-f]{32}\.(provider|verifier)\.mbongo\.internal$/;

export function createRelay({ pool, verifier, users }) {
  const open = new Map(); // user → tunnels open now
  let verifying = 0; // tunnels open to the verifier
  const total = () => [...open.values()].reduce((a, b) => a + b, 0);

  /** A service that this user may reach: its plain address, and the private one its operator registered. Or null. */
  async function find(user, name) {
    const role = NAME.exec(name)?.[1];
    if (role === "provider") return pool.permitted(user, name);
    const chosen = role === "verifier" ? verifier() : null;
    return chosen?.private_url && serverName("verifier", chosen.address) === name ? { url: chosen.url, private_url: chosen.private_url } : null;
  }
  /** Where a tunnel goes: an address on this computer with a port, as admin.mjs writes it. Anything else is refused, never resolved. */
  const place = (url) => {
    const m = /^http:\/\/(127\.0\.0\.1|\[::1\]):([0-9]{1,5})$/.exec(String(url));
    const port = Number(m?.[2]);
    return m && port >= 1 && port <= 65535 ? { host: m[1].replace(/[[\]]/g, ""), port } : null;
  };

  /** At most `limit` bytes of a body, or null: a service cannot make this gateway hold more. */
  async function bounded(answer, limit) {
    if (Number(answer.headers.get("content-length") ?? 0) > limit) return null;
    const parts = [];
    let size = 0;
    for await (const part of answer.body ?? []) { size += part.length; if (size > limit) return null; parts.push(part); }
    return Buffer.concat(parts).toString("utf8");
  }

  /** What the service signed about its channel, as it signed it. The consumer checks it; a change here would be refused there. */
  async function identity(user, name) {
    const found = await find(user, name);
    if (!found) return null;
    try {
      const answer = await fetch(`${found.url}/v1/encryption-identity`, { signal: AbortSignal.timeout(3000), redirect: "error" });
      const text = answer.ok ? await bounded(answer, IDENTITY_BYTES) : null;
      const { identity, signature } = JSON.parse(text);
      return typeof identity === "string" && typeof signature === "string" ? { identity, signature } : null;
    } catch { return null; }
  }

  async function tunnel(req, socket, head) {
    const refuse = (status, reason) => { socket.end(`HTTP/1.1 ${status} ${reason}\r\nconnection: close\r\ncontent-length: 0\r\n\r\n`); };
    const key = /^Bearer (\S+)$/.exec(req.headers["proxy-authorization"] ?? "")?.[1];
    const user = key && users.find(key);
    if (!user) return refuse(407, "Proxy Authentication Required");
    const name = /^([a-z0-9.]+):443$/.exec(req.url)?.[1] ?? "";
    const found = await find(user, name);
    if (!found) return refuse(404, "Not Found");
    const to = place(found.private_url);
    if (!to) return refuse(502, "Bad Gateway"); // a registry edited by hand: the operator must correct it
    const mine = open.get(user.name) ?? 0;
    const counted = name.includes(".provider.");
    if (mine >= TUNNELS_PER_USER || total() >= TUNNELS) return refuse(429, "Too Many Requests");
    if (!counted && verifying >= VERIFIER_TUNNELS) return refuse(429, "Too Many Requests");
    // A connection to a provider counts as one request, once it is made: one connection can carry several of a job's requests.
    // A verification is not counted, as on the page.
    if (counted && users.used(user) >= user.requests_per_day) return refuse(429, "Too Many Requests");
    if (socket.destroyed) return;

    open.set(user.name, mine + 1);
    if (!counted) verifying++;
    const service = connect(to);
    let ended = false;
    const end = () => {
      if (ended) return;
      ended = true;
      clearTimeout(life);
      open.set(user.name, open.get(user.name) - 1);
      if (!counted) verifying--;
      socket.destroy();
      service.destroy();
    };
    const life = setTimeout(end, LIFETIME_MS);
    life.unref();
    for (const s of [socket, service]) {
      s.setNoDelay(true); // bytes are passed on as they come: TLS records are already whole
      s.setTimeout(IDLE_MS, end);
      s.on("error", end).on("close", end);
    }
    service.on("connect", () => {
      // A count that cannot be written ends this tunnel, and not the gateway.
      let taken = true;
      if (counted) { try { taken = users.take(user); } catch { taken = false; } }
      if (!taken) return end();
      // Counted from here: bytes that came early wait in the socket, and are not lost.
      for (const s of [socket, service]) {
        let bytes = 0;
        s.on("data", (chunk) => { bytes += chunk.length; if (bytes > BYTES) end(); });
      }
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
