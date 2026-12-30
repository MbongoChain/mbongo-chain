// Independent verification, as the gateway does it: it passes an answer's evidence to the verifier its operator chose, and
// says what came back. The evidence stays with the person who asked. Here, only the signed report is kept: it has no content.
import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { ComputeError, readEvidence } from "./compute.mjs";

export function createVerification({ dir, providers, verifier, recompute }) {
  const busy = new Set(); // users with a verification running

  /** Who verifies, for the page. `operator` is null when the operator of this gateway runs it too. */
  function describe() {
    const v = verifier();
    return v && { name: v.name, address: v.address, operator: v.operator ?? null, automatic: v.automatic === true && !v.operator };
  }

  async function verify(user, body) {
    const evidence = readEvidence(body);
    const chosen = verifier();
    if (!chosen) throw new ComputeError("not_found", "This gateway has no verifier.");
    if (busy.has(user.name)) throw new ComputeError("busy", "One verification at a time. Try again when it ends.");
    busy.add(user.name);
    try {
      const { outcome, reasons, report, signed } = await recompute(chosen, evidence);
      if (signed) {
        mkdirSync(path.join(dir, "reports"), { recursive: true });
        writeFileSync(path.join(dir, "reports", `${report.subject.task_id}-${report.issued_at}.json`), JSON.stringify(signed) + "\n");
      }
      // A difference is not a proof of bad faith. But nobody else is sent there until the operator has looked.
      const provider = providers.list().find((e) => report && e.executor.replace(/^0x/, "") === report.subject.executor);
      if (outcome === "MISMATCH" && provider && !provider.suspended) {
        providers.suspend(provider.name, { at: report.issued_at, task_id: report.subject.task_id, reason: "VERIFICATION_MISMATCH" });
      }
      return { outcome, reasons, verifier: describe(), report, signed };
    } finally { busy.delete(user.name); }
  }
  return { describe, verify };
}
