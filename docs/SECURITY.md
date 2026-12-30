# Security

## Reporting

Please report suspected vulnerabilities through GitHub's private Security Advisories feature for `opendeveloper-ai/gpui-blocks`. Include affected version/revision, impact, reproduction steps, and a safe contact method. Do not post credentials or private exploit data in a public issue.

## Current review

No project-defined unsafe blocks were found in the reviewed crate sources; occurrences of the word `unsafe` are in platform capability descriptions and documentation. Asset import paths validate sizes and indices and use bounded worker queues. Cancellation prevents publication but does not interrupt active decode work. The initial GitHub Security workflow identified vulnerable transitive `zbus` and `zvariant` releases. The lockfile now selects fixed compatible releases, and the GitHub Security workflow passed on the released source commit.

The pinned GPUI Kit revision and the full transitive graph must be included in advisory review. A clean compile does not establish dependency security. No fuzzing, penetration testing, or device-loss recovery review has been completed.

## Maintainer response

Maintainers should triage reports privately, reproduce on the smallest affected configuration, identify affected tags, publish a fix and advisory together when practical, and avoid exposing report details before users can update.

