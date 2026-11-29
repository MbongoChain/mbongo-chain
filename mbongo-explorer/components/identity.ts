import { cache } from "react";
import { getChainIdentityStatus, type ChainIdentityStatus } from "@/lib/chain";

/**
 * The chain identity status, asked once per request however many components
 * need it (React `cache`), and for at most 2 s across requests (`lib/chain.ts`).
 * Server-only: the configuration and the endpoint never reach the browser.
 */
export const loadIdentity = cache(async (): Promise<ChainIdentityStatus> => {
  try {
    const status = await getChainIdentityStatus();
    // Server log only: which setting is malformed, never its value.
    if (status.status === "MISCONFIGURED") console.error(`explorer: configuration ${status.variable} malformed`);
    return status;
  } catch {
    console.error("explorer: unexpected failure");
    return { status: "UNAVAILABLE", reason: "unavailable" };
  }
});
