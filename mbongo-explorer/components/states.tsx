import Link from "next/link";
import type { FailureView } from "@/lib/view";

/** An error, empty or unavailable state, with a fixed safe message. */
export function StateCard({
  title,
  message,
  tone = "error",
  back,
}: {
  title: string;
  message: string;
  tone?: "error" | "busy";
  back?: { href: string; label: string };
}) {
  return (
    <>
      {back && (
        <Link href={back.href} className="back-link">
          &larr; {back.label}
        </Link>
      )}
      <div className={tone === "busy" ? "error-card busy-card" : "error-card"} role="alert">
        <h2>{title}</h2>
        <p>{message}</p>
      </div>
    </>
  );
}

export function FailureCard({ failure, back }: { failure: FailureView; back?: { href: string; label: string } }) {
  return (
    <StateCard
      title={failure.title}
      message={failure.message}
      tone={failure.state === "BUSY" ? "busy" : "error"}
      back={back}
    />
  );
}

/** A loading placeholder that assistive technology announces. */
export function Loading({ label }: { label: string }) {
  return (
    <div className="loading-card" role="status" aria-live="polite">
      <span className="spinner" aria-hidden="true" />
      {label}
    </div>
  );
}
