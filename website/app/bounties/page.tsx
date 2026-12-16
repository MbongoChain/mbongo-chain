import Link from "next/link";
import { GITHUB } from "@/app/constants";

export const metadata = {
  title: "Contribution record",
  description:
    "How contributions to MbongoChain are recorded. There is no MBO token today, and this page promises no payment.",
};

const STEPS = [
  {
    title: "Pick an issue",
    desc: "Choose an open GitHub issue, and say in it that you are working on it.",
  },
  {
    title: "Open a pull request",
    desc: "Target the dev branch. Maintainers review it, and the continuous integration checks must pass.",
  },
  {
    title: "Your work is credited",
    desc: "A merged contribution stays in the public history of the repository, under your name.",
  },
];

const FACTS = [
  {
    title: "There is no MBO token to receive.",
    desc: "MBO exists today only as test balances on a private, experimental network. They have no value.",
  },
  {
    title: "There is no token sale, and no date for a token.",
    desc: "No supply, issuance or distribution has been decided. The experimental amounts say nothing about a future supply.",
  },
  {
    title: "This page promises no payment.",
    desc: "Please do not contribute in expectation of a payment in MBO.",
  },
];

const RECORD = [
  "The public ledger is the record of contributions noted under the bounty program.",
  "It is append-only: existing entries are neither edited nor deleted, and this page changes none of them.",
  "Questions about an entry go to a GitHub issue that names the ledger row.",
];

const H2 = "text-2xl font-semibold text-slate-900 dark:text-slate-100 mb-6";

export default function BountiesPage() {
  return (
    <article className="mx-auto max-w-5xl px-4 sm:px-6 lg:px-8 py-16 sm:py-24">
      <header className="mb-16">
        <h1 className="text-3xl sm:text-4xl font-bold text-slate-900 dark:text-slate-100 mb-4">
          Contribution record
        </h1>
        <p className="text-lg text-slate-600 dark:text-slate-400 max-w-2xl">
          MbongoChain is open source, and contributions are welcome. This page explains how they are recorded, and what
          does not exist today.
        </p>
      </header>

      <section className="mb-16">
        <h2 className={H2}>How to contribute</h2>
        <div className="grid sm:grid-cols-3 gap-4">
          {STEPS.map((item, i) => (
            <div key={item.title} className="rounded-lg border border-slate-200 dark:border-slate-800 p-5">
              <div className="inline-flex h-7 w-7 items-center justify-center rounded-full bg-mbongo-100 dark:bg-mbongo-950/40 text-mbongo-700 dark:text-mbongo-400 text-sm font-semibold mb-3">
                {i + 1}
              </div>
              <h3 className="font-semibold text-slate-900 dark:text-slate-100 mb-2">{item.title}</h3>
              <p className="text-sm text-slate-600 dark:text-slate-400 leading-relaxed">{item.desc}</p>
            </div>
          ))}
        </div>
      </section>

      <section className="mb-16">
        <h2 className={H2}>No token and no payment today</h2>
        <div className="rounded-lg border border-slate-200 dark:border-slate-800 p-6 space-y-4">
          {FACTS.map((item) => (
            <p key={item.title} className="text-sm text-slate-600 dark:text-slate-400">
              <strong className="text-slate-900 dark:text-slate-100">{item.title}</strong> {item.desc}
            </p>
          ))}
        </div>
      </section>

      <section className="mb-16">
        <h2 className={H2}>The public ledger</h2>
        <ul className="space-y-2">
          {RECORD.map((item) => (
            <li key={item} className="flex items-start gap-2 text-sm text-slate-600 dark:text-slate-400">
              <span className="mt-1.5 h-1.5 w-1.5 rounded-full shrink-0 bg-mbongo-500" />
              {item}
            </li>
          ))}
        </ul>
      </section>

      <section className="flex flex-col sm:flex-row gap-4">
        <Link
          href="/contribute/"
          className="inline-flex items-center justify-center rounded-lg bg-slate-900 dark:bg-slate-100 text-white dark:text-slate-900 px-6 py-3 font-medium hover:bg-slate-800 dark:hover:bg-slate-200 transition-colors"
        >
          Start contributing
        </Link>
        <a
          href={GITHUB.docs.bountyLedger}
          target="_blank"
          rel="noopener noreferrer"
          className="inline-flex items-center justify-center rounded-lg border-2 border-slate-300 dark:border-slate-600 text-slate-900 dark:text-slate-100 px-6 py-3 font-medium hover:border-mbongo-500 hover:text-mbongo-600 dark:hover:text-mbongo-400 transition-colors"
        >
          View the public ledger
        </a>
      </section>
    </article>
  );
}
