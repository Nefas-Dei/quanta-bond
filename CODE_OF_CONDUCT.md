# Code of Conduct

Copyright 2026 Nefas Dei. This document is released under the Apache
License, Version 2.0 (see `LICENSE`).

## Our pledge

We pledge to make participation in the Quanta Bond project a
harassment-free experience for everyone, regardless of age, body size,
visible or invisible disability, ethnicity, sex characteristics,
gender identity and expression, level of experience, education,
socio-economic status, nationality, personal appearance, race,
caste, colour, religion, or sexual identity and orientation.

We pledge to act and interact in ways that contribute to an open,
welcoming, diverse, inclusive, and healthy community.

## Our standards

Examples of behaviour that contributes to a positive environment:

- Demonstrating empathy and kindness toward other people
- Being respectful of differing opinions, viewpoints, and experiences
- Giving and gracefully accepting constructive feedback
- Accepting responsibility and apologising to those affected by our
  mistakes, and learning from the experience
- Focusing on what is best not just for us as individuals, but for the
  overall community

Examples of unacceptable behaviour:

- The use of sexualised language or imagery, and sexual attention or
  advances of any kind
- Trolling, insulting or derogatory comments, and personal or
  political attacks
- Public or private harassment
- Publishing others' private information, such as a physical or email
  address, without their explicit permission
- Other conduct which could reasonably be considered inappropriate in
  a professional setting

## Enforcement responsibilities

Project maintainers are responsible for clarifying and enforcing these
standards and will take appropriate and fair corrective action in
response to any behaviour that they deem inappropriate, threatening,
offensive, or harmful.

Maintainers have the right and responsibility to remove, edit, or
reject comments, commits, code, wiki edits, issues, and other
contributions that are not aligned to this Code of Conduct, and will
communicate reasons for moderation decisions when appropriate.

Report unacceptable behaviour privately to the maintainer (via the
GitHub profile linked from the repository — see `CONTRIBUTING.md`)
rather than in public threads. Reports are reviewed promptly and
treated with discretion.

## Scope

This Code of Conduct applies within all project spaces (repository,
issues, pull requests, discussions, and project communications), and
also applies when an individual is officially representing the project
in public spaces.

## Enforcement guidelines

Maintainers will follow these guidelines in determining the
consequences for any action they deem in violation of this Code:

1. **Correction.** *Impact:* inappropriate language or minor disruption.
   *Consequence:* a private, written warning; clarity around the nature
   of the violation and an expectation for changed behaviour.
2. **Warning.** *Impact:* a violation through a single incident or series
   of actions. *Consequence:* a warning with consequences for continued
   behaviour; no interaction with the people involved for a specified
   period, including unsolicited interaction with maintainers.
3. **Temporary ban.** *Impact:* a serious violation, or a sustained pattern
   of inappropriate behaviour. *Consequence:* a temporary ban from any
   sort of interaction or public communication for a specified period.
4. **Permanent ban.** *Impact:* demonstrating a pattern of violation, or
   severe/continued harassment. *Consequence:* a permanent ban from any
   sort of public interaction within the project community.

## Development workflow

Community standards also cover how changes are made. The rules here
are part of being a good citizen of this project (see also
`CONTRIBUTING.md`):

- **`main` stays clean.** Nobody pushes directly to `main`. Every
  change lands through a pull request from a topic branch, and `main`
  should always build and pass its tests.
- **One issue, one branch, one PR.** Each issue gets its own branch
  (`feat/…`, `fix/…`, `docs/…`, `test/…`, `chore/…`) and its own PR
  into `main`. Do not bundle unrelated fixes, features, and version
  bumps into one PR; a PR's diff should tell one story.
- **Version bumps go last, separately.** Release version numbers are
  changed only in a dedicated bump PR *after* the feature PRs it
  covers have merged — never inside a feature PR.
- **Draft while testing.** Open PRs as drafts while work or hardware
  verification is unfinished; mark ready when the test plan in the PR
  body is actually done, then merge (squash is the house style).
- **Keep the on-ramp open.** Maintain at least five open issues
  labelled `good first issue` at all times. When merges drop the
  count below five, the maintainer (or the person merging) files
  replacement small, well-scoped issues before merging more features.
- **Kernel-level, free-software only.** Data-plane behaviour uses
  Linux kernel mechanisms (policy routing, fwmarks, nftables,
  conntrack, kernel MPTCP); no userspace traffic proxying, no
  proprietary dependencies or binary blobs, SPDX/Apache-2.0 headers
  on new files. See `DEPENDENCIES.md` and `CONTRIBUTING.md`.
- **AI assistance is disclosed, not hidden.** AI-assisted work follows
  `AI_USAGE.md`; the human author reviews and tests it and is
  accountable for it, whatever tools produced the draft.
- **Tests travel with the change.** `cargo test` must pass, and
  routing/network changes must state their hardware or netns
  verification in the PR. Unverified claims do not merge.

## Attribution

This Code of Conduct is adapted from the [Contributor
Covenant](https://www.contributor-covenant.org/), version 2.1,
with project-specific workflow rules added. Community standards are
inspired by Mozilla's code of conduct enforcement ladder.
