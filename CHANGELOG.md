# Changelog

Dates are UTC. One line per release, what changed and why, so a reader of the diff has the
sentence beside it.

## 0.1.0-pre.2

- Rename the public field `ring::Placement.second` to `ring::Placement.wrapped`, the length of the wrapped run, because the shared naming check refuses an ordinal past `first`.

## 0.1.0-pre.1

- First version.

## BUGS

- The template's lag check guards the CI pin, not this file; a change that matters to a user of
  the crate belongs in a release line here.
