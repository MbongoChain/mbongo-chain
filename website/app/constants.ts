export const SITE = {
  name: "MbongoChain",
  organization: "Mbongo Labs",
  tagline: "Infrastructure for the intelligent economy.",
  description:
    "MbongoChain is an experimental Rust blockchain by Mbongo Labs for verifiable compute. Work runs off-chain. The chain records which task was asked for, and a signed receipt for its result.",
  domain: "mbongochain.org",
};

export const GITHUB = {
  repo: "https://github.com/MbongoChain/mbongo-chain",
  issues: "https://github.com/MbongoChain/mbongo-chain/issues",
  issuesPhase2:
    "https://github.com/MbongoChain/mbongo-chain/issues?q=is%3Aissue+label%3Aphase-2",
  explorer: "https://github.com/MbongoChain/mbongo-chain/tree/dev/mbongo-explorer",
  milestone:
    "https://github.com/MbongoChain/mbongo-chain/blob/dev/docs/runbooks/PRIVATE_NETWORK_DEPLOYMENT.md#13-first-run-on-separate-machines-2026-12-15",
  vision:
    "https://github.com/MbongoChain/mbongo-chain/blob/dev/docs/strategy/MBONGO_LABS_VISION.md",
  contributing:
    "https://github.com/MbongoChain/mbongo-chain/blob/main/CONTRIBUTING.md",
  readme: "https://github.com/MbongoChain/mbongo-chain/blob/main/README.md",
  docs: {
    recruitment:
      "https://github.com/MbongoChain/mbongo-chain/blob/main/docs/recruitment.md",
    onboarding:
      "https://github.com/MbongoChain/mbongo-chain/blob/main/docs/onboarding.md",
    bountyLedger:
      "https://github.com/MbongoChain/mbongo-chain/blob/main/docs/BOUNTY_LEDGER_PUBLIC.md",
    vision:
      "https://github.com/MbongoChain/mbongo-chain/blob/main/docs/vision.md",
    architecture:
      "https://github.com/MbongoChain/mbongo-chain/blob/main/docs/architecture_master_overview.md",
    gettingStarted:
      "https://github.com/MbongoChain/mbongo-chain/blob/main/docs/getting_started.md",
  },
};

export const NAV_LINKS = [
  { href: "/", label: "Home" },
  { href: "/roadmap/", label: "Roadmap" },
  { href: "/contribute/", label: "Contribute" },
  { href: "/bounties/", label: "Bounties" },
  { href: "/docs/", label: "Docs" },
] as const;
