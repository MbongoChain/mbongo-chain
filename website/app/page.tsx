import Link from "next/link";
import { SITE, GITHUB } from "./constants";

/** Facts recorded in section 13 of docs/runbooks/PRIVATE_NETWORK_DEPLOYMENT.md. */
const MILESTONE = [
  { value: "3", label: "nodes on separate machines, in France and Canada, on Linux and Windows" },
  { value: "25 of 25", label: "test transfers included" },
  { value: "8", label: "reference compute workflows, each with a receipt anchored on-chain" },
];

const EXPLORER = [
  "Network identity, checked against the operator's own configuration",
  "Blocks, with their producer, hashes and transactions",
  "Transactions, with a hash computed by the Explorer itself",
  "Compute tasks, and the receipts anchored for them",
];

const DIRECTIONS = [
  { title: "Post-quantum cryptography", status: "Research", desc: "Nothing in MbongoChain is quantum-resistant today. A design needs an accepted RFC first." },
  { title: "AI inference", status: "In development", desc: "One workflow is demonstrated: extracting structured data from a document, on CPU. Wider use is the next step." },
  { title: "Brok AI", status: "Concept", desc: "A conversational AI application meant to run on this compute layer. Not built yet." },
  { title: "Wallet", status: "Deferred", desc: "It waits for an approved post-quantum design. There is no MbongoChain wallet today." },
  { title: "Developer and provider tools", status: "In development", desc: "A TypeScript SDK, a job client and a provider service exist. Simpler ways to use them do not yet." },
  { title: "GPU, memory and storage", status: "Research", desc: "Compute runs on CPU today. Other resources are directions, not features." },
];

export default function HomePage() {
  return (
    <>
      {/* Hero */}
      <section className="relative overflow-hidden">
        <div className="absolute inset-0 -z-10 bg-[radial-gradient(45%_50%_at_50%_0%,rgba(34,197,94,0.08),transparent)] dark:bg-[radial-gradient(45%_50%_at_50%_0%,rgba(34,197,94,0.04),transparent)]" />
        <div className="mx-auto max-w-5xl px-4 sm:px-6 lg:px-8 pt-20 pb-16 sm:pt-32 sm:pb-24 text-center">
          <div className="inline-flex items-center gap-2 rounded-full border border-mbongo-200 dark:border-mbongo-900 bg-mbongo-50 dark:bg-mbongo-950/30 px-4 py-1.5 text-sm text-mbongo-700 dark:text-mbongo-400 mb-8">
            <span className="relative flex h-2 w-2">
              <span className="animate-pulse-dot absolute inline-flex h-full w-full rounded-full bg-mbongo-500 opacity-75" />
              <span className="relative inline-flex h-2 w-2 rounded-full bg-mbongo-500" />
            </span>
            Experimental private network
          </div>

          <h1 className="text-4xl sm:text-5xl lg:text-6xl font-bold tracking-tight text-slate-900 dark:text-slate-100 mb-6 text-balance">
            {SITE.name}
          </h1>

          <p className="text-xl sm:text-2xl font-medium text-slate-800 dark:text-slate-200 mb-4">
            {SITE.tagline}
          </p>

          <p className="text-lg sm:text-xl text-slate-600 dark:text-slate-400 max-w-2xl mx-auto mb-10 leading-relaxed">
            {SITE.description}
          </p>

          <div className="flex flex-col sm:flex-row items-center justify-center gap-4">
            <a
              href={GITHUB.repo}
              target="_blank"
              rel="noopener noreferrer"
              className="inline-flex items-center gap-2 rounded-lg bg-slate-900 dark:bg-slate-100 text-white dark:text-slate-900 px-6 py-3 font-medium hover:bg-slate-800 dark:hover:bg-slate-200 transition-colors"
            >
              <svg
                className="h-5 w-5"
                viewBox="0 0 16 16"
                fill="currentColor"
                aria-hidden="true"
              >
                <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0016 8c0-4.42-3.58-8-8-8z" />
              </svg>
              GitHub Repository
            </a>
            <Link
              href="/contribute/"
              className="inline-flex items-center justify-center rounded-lg border-2 border-slate-300 dark:border-slate-600 text-slate-900 dark:text-slate-100 px-6 py-3 font-medium hover:border-mbongo-500 hover:text-mbongo-600 dark:hover:text-mbongo-400 transition-colors"
            >
              Contribute
            </Link>
          </div>
        </div>
      </section>

      {/* Content sections */}
      <article className="mx-auto max-w-5xl px-4 sm:px-6 lg:px-8 pb-16 sm:pb-24">
        {/* Mbongo Labs and MbongoChain */}
        <section className="mb-16">
          <h2 className="text-2xl font-semibold text-slate-900 dark:text-slate-100 mb-4">
            Mbongo Labs and MbongoChain
          </h2>
          <p className="text-slate-600 dark:text-slate-400 leading-relaxed max-w-3xl mb-4">
            {SITE.name} works on open, verifiable infrastructure for computing and artificial
            intelligence. {SITE.protocol} is its foundation: a blockchain written in Rust that records commitments and
            receipts. It does not run AI models or other workloads itself.
          </p>
          <p className="text-slate-600 dark:text-slate-400 leading-relaxed max-w-3xl">
            Someone asks for a task, a provider runs it off-chain, and the provider signs a receipt that is anchored on
            the chain. Anyone who reads the chain can check who signed that receipt, and for which task.
          </p>
        </section>

        {/* Milestone */}
        <section className="mb-16">
          <h2 className="text-2xl font-semibold text-slate-900 dark:text-slate-100 mb-4">
            December 15, 2026: first private network on separate machines
          </h2>
          <div className="grid sm:grid-cols-3 gap-4 mb-4">
            {MILESTONE.map((item) => (
              <div key={item.label} className="rounded-lg border border-slate-200 dark:border-slate-800 p-5">
                <p className="text-2xl font-semibold text-mbongo-600 dark:text-mbongo-400">{item.value}</p>
                <p className="text-sm text-slate-600 dark:text-slate-400 mt-1">{item.label}</p>
              </div>
            ))}
          </div>
          <p className="text-slate-600 dark:text-slate-400 leading-relaxed max-w-3xl">
            This network is private and experimental, with one block producer and test balances only. There is no
            public testnet, no mainnet and no token sale. It has had no independent security audit, and the
            project&apos;s full acceptance criteria are not met yet.{" "}
            <a href={GITHUB.milestone} target="_blank" rel="noopener noreferrer" className="text-mbongo-600 dark:text-mbongo-400 hover:underline">
              Read the evidence and what is still open
            </a>
            .
          </p>
        </section>

        {/* AI inference */}
        <section className="mb-16">
          <h2 className="text-2xl font-semibold text-slate-900 dark:text-slate-100 mb-4">
            A real AI model, with a receipt on-chain
          </h2>
          <p className="text-slate-600 dark:text-slate-400 leading-relaxed max-w-3xl mb-4">
            On December 16, 2026, a Qwen3-4B language model read a synthetic CV and returned structured data, in 57
            seconds on a laptop CPU. The task and its signed receipt are recorded on the private network, and the
            client checked that the receipt matches the result.
          </p>
          <p className="text-slate-600 dark:text-slate-400 leading-relaxed max-w-3xl">
            This was one document-extraction run, with the client and the provider on the same machine. It is not a
            chat application, and the accuracy of the extraction was not assessed.{" "}
            <a href={GITHUB.inferenceNotes} target="_blank" rel="noopener noreferrer" className="text-mbongo-600 dark:text-mbongo-400 hover:underline">
              Read the technical notes
            </a>
            .
          </p>
        </section>

        {/* Explorer */}
        <section className="mb-16">
          <h2 className="text-2xl font-semibold text-slate-900 dark:text-slate-100 mb-4">
            Mbongo Explorer
          </h2>
          <p className="text-slate-600 dark:text-slate-400 leading-relaxed max-w-3xl mb-4">
            The Explorer is a read-only web interface. It already reads the private network and shows:
          </p>
          <ul className="space-y-2 mb-4">
            {EXPLORER.map((item) => (
              <li key={item} className="flex items-start gap-2 text-sm text-slate-600 dark:text-slate-400">
                <span className="mt-1.5 h-1.5 w-1.5 rounded-full shrink-0 bg-mbongo-500" />
                {item}
              </li>
            ))}
          </ul>
          <p className="text-slate-600 dark:text-slate-400 leading-relaxed max-w-3xl">
            There is no public instance. You can run it against your own node from{" "}
            <a href={GITHUB.explorer} target="_blank" rel="noopener noreferrer" className="text-mbongo-600 dark:text-mbongo-400 hover:underline">
              its source
            </a>
            .
          </p>
        </section>

        {/* Why it exists */}
        <section className="mb-16">
          <h2 className="text-2xl font-semibold text-slate-900 dark:text-slate-100 mb-6">
            Why It Exists
          </h2>
          <div className="grid sm:grid-cols-3 gap-6">
            {[
              {
                title: "Compute",
                desc: "AI inference and scientific compute are increasingly performed off-chain. MbongoChain records what was asked and who signed for the result, so that a client can check both.",
                icon: (
                  <svg
                    className="h-5 w-5"
                    viewBox="0 0 24 24"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth={1.5}
                  >
                    <rect x={4} y={4} width={16} height={16} rx={2} />
                    <rect x={9} y={9} width={6} height={6} />
                    <line x1={9} y1={1} x2={9} y2={4} />
                    <line x1={15} y1={1} x2={15} y2={4} />
                    <line x1={9} y1={20} x2={9} y2={23} />
                    <line x1={15} y1={20} x2={15} y2={23} />
                    <line x1={20} y1={9} x2={23} y2={9} />
                    <line x1={20} y1={14} x2={23} y2={14} />
                    <line x1={1} y1={9} x2={4} y2={9} />
                    <line x1={1} y1={14} x2={4} y2={14} />
                  </svg>
                ),
              },
              {
                title: "Openness",
                desc: "Anyone can contribute. The codebase, documentation, and bounty ledger are public and append-only. No gatekeeping.",
                icon: (
                  <svg
                    className="h-5 w-5"
                    viewBox="0 0 24 24"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth={1.5}
                  >
                    <path d="M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2z" />
                    <line x1={2} y1={12} x2={22} y2={12} />
                    <path d="M12 2c2.5 2.5 4 6 4 10s-1.5 7.5-4 10c-2.5-2.5-4-6-4-10s1.5-7.5 4-10z" />
                  </svg>
                ),
              },
              {
                title: "Correctness",
                desc: "Every node checks receipts with the same deterministic rules. A valid receipt does not prove that the result is right.",
                icon: (
                  <svg
                    className="h-5 w-5"
                    viewBox="0 0 24 24"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth={1.5}
                  >
                    <path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z" />
                    <polyline points="9 12 11 14 15 10" />
                  </svg>
                ),
              },
            ].map((item) => (
              <div
                key={item.title}
                className="rounded-lg border border-slate-200 dark:border-slate-800 p-5 hover:border-slate-300 dark:hover:border-slate-700 transition-colors"
              >
                <div className="inline-flex h-9 w-9 items-center justify-center rounded-lg bg-mbongo-50 dark:bg-mbongo-950/30 text-mbongo-600 dark:text-mbongo-400 mb-3">
                  {item.icon}
                </div>
                <h3 className="font-semibold text-slate-900 dark:text-slate-100 mb-2">
                  {item.title}
                </h3>
                <p className="text-sm text-slate-600 dark:text-slate-400 leading-relaxed">
                  {item.desc}
                </p>
              </div>
            ))}
          </div>
        </section>

        {/* How Verification Works */}
        <section className="mb-16">
          <h2 className="text-2xl font-semibold text-slate-900 dark:text-slate-100 mb-4">
            How Verification Works
          </h2>
          <p className="text-slate-600 dark:text-slate-400 leading-relaxed max-w-3xl mb-6">
            A receipt proves who signed for a result and for which task. It does not
            prove that the result is correct.
          </p>
          <div className="grid sm:grid-cols-2 gap-6">
            {[
              {
                step: "1",
                title: "Task on-chain",
                desc: "A client commits a task to the chain: who may run it, and a fingerprint of the private input. The input itself stays off-chain.",
              },
              {
                step: "2",
                title: "Work off-chain",
                desc: "The named provider runs the task on its own machine, then signs a receipt with a fingerprint of the result.",
              },
              {
                step: "3",
                title: "Receipt on-chain",
                desc: "Nodes check the signature and that the receipt belongs to the task, then record it. They do not run the work again.",
              },
              {
                step: "4",
                title: "Check by the client",
                desc: "The client compares the result it received with the fingerprint in the receipt. Payment for compute does not exist yet.",
              },
            ].map((item) => (
              <div
                key={item.step}
                className="rounded-lg border border-slate-200 dark:border-slate-800 p-5"
              >
                <div className="inline-flex h-7 w-7 items-center justify-center rounded-full bg-mbongo-100 dark:bg-mbongo-950/40 text-mbongo-700 dark:text-mbongo-400 text-sm font-semibold mb-3">
                  {item.step}
                </div>
                <h3 className="font-semibold text-slate-900 dark:text-slate-100 mb-2">
                  {item.title}
                </h3>
                <p className="text-sm text-slate-600 dark:text-slate-400 leading-relaxed">
                  {item.desc}
                </p>
              </div>
            ))}
          </div>
        </section>

        {/* Directions */}
        <section className="mb-16">
          <h2 className="text-2xl font-semibold text-slate-900 dark:text-slate-100 mb-4">
            Future directions
          </h2>
          <p className="text-slate-600 dark:text-slate-400 leading-relaxed max-w-3xl mb-6">
            These are directions, not promises or dates. See the{" "}
            <a href={GITHUB.vision} target="_blank" rel="noopener noreferrer" className="text-mbongo-600 dark:text-mbongo-400 hover:underline">
              proposed vision
            </a>
            .
          </p>
          <div className="grid sm:grid-cols-2 gap-4">
            {DIRECTIONS.map((item) => (
              <div key={item.title} className="rounded-lg border border-slate-200 dark:border-slate-800 p-5">
                <div className="flex items-center justify-between gap-3 mb-2">
                  <h3 className="font-medium text-slate-900 dark:text-slate-100">{item.title}</h3>
                  <span className="shrink-0 rounded-full bg-slate-100 dark:bg-slate-800 text-slate-600 dark:text-slate-400 px-3 py-1 text-xs font-medium">
                    {item.status}
                  </span>
                </div>
                <p className="text-sm text-slate-600 dark:text-slate-400">{item.desc}</p>
              </div>
            ))}
          </div>
        </section>

        {/* Tech summary */}
        <section>
          <h2 className="text-2xl font-semibold text-slate-900 dark:text-slate-100 mb-4">
            Technical Foundation
          </h2>
          <div className="rounded-lg border border-slate-200 dark:border-slate-800 p-6 bg-slate-50 dark:bg-slate-900/50">
            <div className="grid grid-cols-2 sm:grid-cols-4 gap-6 text-center">
              {[
                { label: "core protocol implementation", value: "Rust" },
                { label: "hashing", value: "BLAKE3" },
                { label: "signatures", value: "Ed25519" },
                { label: "block production today", value: "One signing authority" },
              ].map((item) => (
                <div key={item.label}>
                  <p className="text-lg font-semibold font-mono text-mbongo-600 dark:text-mbongo-400">
                    {item.value}
                  </p>
                  <p className="text-xs text-slate-500 dark:text-slate-500 mt-1">
                    {item.label}
                  </p>
                </div>
              ))}
            </div>
          </div>
        </section>
      </article>
    </>
  );
}
