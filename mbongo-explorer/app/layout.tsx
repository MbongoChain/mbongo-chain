import type { Metadata, Viewport } from "next";
import Link from "next/link";
import { Suspense } from "react";
import { NetworkBadge } from "@/components/network-badge";
import "./globals.css";

// Rendered per request, never at build time: a build must not call the node.
export const dynamic = "force-dynamic";

export const metadata: Metadata = {
  title: "Mbongo Explorer",
  description: "Read-only block explorer for Mbongo Chain",
};

export const viewport: Viewport = {
  width: "device-width",
  initialScale: 1,
};

export default function RootLayout({
  children,
}: {
  children: React.ReactNode;
}) {
  return (
    <html lang="en">
      <body>
        <a href="#content" className="skip-link">
          Skip to content
        </a>
        <header className="header">
          <div className="container header-inner">
            <h1>
              <Link href="/">Mbongo Explorer</Link>
            </h1>
            <nav aria-label="Main" className="header-nav">
              <Link href="/">Overview</Link>
              <Link href="/blocks">Blocks</Link>
              <Link href="/transactions">Transactions</Link>
            </nav>
            <Suspense
              fallback={
                <span className="network-badge">
                  <span className="badge badge-neutral">Checking network…</span>
                </span>
              }
            >
              <NetworkBadge />
            </Suspense>
          </div>
        </header>
        <main id="content" className="container">
          {children}
        </main>
      </body>
    </html>
  );
}
