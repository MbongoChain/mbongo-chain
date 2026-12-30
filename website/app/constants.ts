export const SITE = {
  name: "Mbongo Labs",
  protocol: "MbongoChain",
  tagline: "Infrastructure for the intelligent economy.",
  description:
    "Mbongo Labs builds MbongoChain, an experimental blockchain for verifiable compute. Work runs off-chain. The chain records which task was asked for, and a signed receipt for its result.",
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
  inferenceNotes:
    "https://github.com/MbongoChain/mbongo-chain/blob/dev/docs/product/AI_INFERENCE_DEMONSTRATION_2026-12-16.md",
  contributing:
    "https://github.com/MbongoChain/mbongo-chain/blob/main/CONTRIBUTING.md",
  readme: "https://github.com/MbongoChain/mbongo-chain/blob/main/README.md",
  docs: {
    recruitment:
      "https://github.com/MbongoChain/mbongo-chain/blob/main/docs/recruitment.md",
    onboarding:
      "https://github.com/MbongoChain/mbongo-chain/blob/main/docs/onboarding.md",
    bountyLedger:
      "https://github.com/MbongoChain/mbongo-chain/blob/fec6b3ed058ab304d66dcf41ecfacbbc1a2a9589/docs/BOUNTY_LEDGER_PUBLIC.md",
    vision:
      "https://github.com/MbongoChain/mbongo-chain/blob/dev/docs/VISION_v2.md",
    index:
      "https://github.com/MbongoChain/mbongo-chain/blob/dev/docs/INDEX.md",
    gettingStarted:
      "https://github.com/MbongoChain/mbongo-chain/blob/main/docs/getting_started.md",
  },
};

export const NAV_LINKS = [
  { href: "/", label: "Home" },
  { href: "/roadmap/", label: "Roadmap" },
  { href: "/contribute/", label: "Contribute" },
  { href: "/bounties/", label: "Contribution record" },
  { href: "/docs/", label: "Docs" },
] as const;
