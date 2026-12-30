# Contributing

Issues and pull requests are welcome. The server is developed inside the main project and copied here, so an
accepted pull request is applied there and comes back with the next version. You stay the author in the text of that commit.

Before a pull request:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
scripts/dev.sh test
```

- `contracts/` is compiled into launchers that people already have. Do not remove or rename anything in it, and
  keep old launchers working.
- A migration that was published never changes. Add a new one, with its `down`.
- A new rule needs a test that fails without it.
- Never include game files, keys, `.env`, dumps or data of real players.
