# How a release is made

1. Put the new version in `Cargo.toml`, `.claude-plugin/plugin.json` and `CHANGELOG.md`, and wait until CI is green.
2. Run the **Release** workflow by hand. It builds and tests all files and publishes nothing.
3. Download its `release-files`, add the signed Android app (`sh android/build.sh key.p12`), and make `SHA256SUMS` over all of them.
4. Sign the text `SeaDive <version>`, a new line and the content of `SHA256SUMS` with the release key: `openssl pkeyutl -sign -rawin -inkey release.pem -in message -out SHA256SUMS.sig`. The app installs an update only with this signature.
5. `gh release create v<version> files/* --title "SeaDive <version> (beta)" --notes-file .github/release-notes.md`

The **After a release** workflow then checks the signature, installs the program on three systems and updates the MCP registry. The keys are never on GitHub.
