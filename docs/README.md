# Documentation

- [LIMITATIONS.md](LIMITATIONS.md): what does not work yet, and the results of
  the acceptance corpus
- [I18N_CAPABILITIES.md](I18N_CAPABILITIES.md): languages, scripts and fonts
- [USAGE.md](../crates/fop-cli/USAGE.md): the `fop` command
- [README.md](../README.md): overview, with the list of crates and examples
- [Acceptance corpus](../tests/corpus/README.md): how output is tested
- [CHANGELOG.md](../CHANGELOG.md) and [TODO.md](../TODO.md)

`cargo doc --workspace --no-deps --open` builds the documentation of the
programming interface.

Every statement here about a capability must be backed by a test or by a
conversion with the `fop` command. If a change removes a limit, change
LIMITATIONS.md in the same commit.
