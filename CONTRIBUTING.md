# Contributing

Thank you for helping. You don't need to write code: test reports from real Windows PCs, Macs and Android phones are the most useful thing right now.

- **An idea, a problem or a complaint:** use the [issue forms](https://github.com/qasimrazamalik-coder/seadive/issues/new/choose).
- **A test report:** run `seadive doctor`, remove anything private from its output, and paste it into a problem report.
- **Code:** for anything large, open an issue first so we can agree on the approach.

## Set up

1. Install Rust 1.85 or newer. On Debian or Ubuntu also run `sudo apt install libx11-dev libxtst-dev libxi-dev libasound2-dev libxkbcommon-dev`.
2. Fork and clone the repository.
3. Run the checks:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -- --fake ui     # the app on a simulated screen
```

The [components page](docs/components.md) explains what each file does. The website is built from `docs/` by `pip install markdown pymdown-extensions 'pygments>=2.20'` and `python website/build.py`.

## Pull requests

- Keep one change per pull request and say how you tested it.
- Add a test when you fix a bug.
- Changes to `safety.rs`, `vault.rs`, `privacy.rs` or `prompt.rs` need a test for the refused case too.
- By contributing, you agree to license your work under MIT or Apache-2.0, like the rest of the project.
