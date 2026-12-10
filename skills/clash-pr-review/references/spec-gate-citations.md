# Spec-gate citation PRs — Hivebrite/hivetests ↔ alumni_connect

These PRs add `hb-spec-gate` annotations to Playwright specs so they cite the
spec-gate rules they prove, plus tracker YAML. Reviewing them is mostly
judging citation honesty, not code behaviour.

## The contract

- Rule text lives in alumni_connect `docs/spec-gate/<area>/rules.md`. Each
  area keeps two ledgers: `elsewhere.yml` — rules another repo proves, one
  `- AC-<ID>` per line under a `<owner>/<repo>:` heading — and `pending.yml` —
  the rules that area itself still owes. **A rule is in one or the other,
  never both**; the prover lists its unproven remainder in its own
  `pending-ext.yml` with `<PARTIAL=...>` entries.
- hivetests' `docs/spec-gate/pending-ext.yml` entry shape:
  `AC-<AREA>-<ID>: <date> <PARTIAL=...> <which tests assert what> (cited partial)`.
- Inline annotation: a test-level options object,
  `{ annotation: [{ type: 'hb-spec-gate', description: 'AC-<ID>' }] }` — the
  only correct Playwright placement; when a test walks only part of a rule
  the description carries `(partial: ...)`.

## The two accepted shapes for a partially-proven rule

Judge every citation against the right one before flagging it:

1. **The owner holds the rule** in its own `pending.yml` (often with its own
   `<PARTIAL=...>` or `<BUG=...>`): the citing test must mark the gap inline —
   `AC-<ID> (partial: what is not asserted)`. A **plain** citation here is a
   real `COVER` finding: a reader concludes the rule is fully walked.
2. **hivetests is the prover**: the `pending-ext.yml` entry carries the
   `<PARTIAL=...>`, and the inline citation may stay plain. Do not flag that
   as inconsistent — this shape is the settled convention.

**Cluster-check before approving:** extract every rule id cited plain in the
  diff, then grep the owner repo's `pending.yml` for those ids — the ids that
  come back are the mismatches. One grep over both files beats reading each
  citation by hand.

## Verifying claims

- "Fixed in <other-repo> PR": read the file **at that PR's head sha**
  (`gh api repos/.../contents/<path>?ref=<sha>`), merged or not — never the
  default branch, which may not carry it.
- "Annotations only, nothing runs differently": prove it — fetch each changed
  spec file at the merge-base and at the head and compare token streams after
  whitespace normalization; the diff is re-wrapped annotation lines plus
  nothing else.
- A rule moved between the two repos (dropped from one tracker, added to the
  other) must be checked on **both** sides before calling the move complete —
  one side edited and the other stale leaves the rule tracked nowhere.
- `<BUG=...>` entries may hold free text where sibling entries use a ticket
  key; that is an accepted convention, not a finding — but ask where the bug
  is tracked if no tracker names it.
