# Security policy

**Please don't report security problems in a public issue.**

Use [private vulnerability reporting](https://github.com/qasimrazamalik-coder/seadive/security/advisories/new), or email iamqasimrazamalik@gmail.com with "SeaDive security" in the subject. Say what happens, how to repeat it, and which version you used.

SeaDive has one maintainer, so there is no guaranteed response time. Only the latest release gets fixes.

## What counts

- The model, a web page, an MCP client or an HTTP caller getting a saved secret
- Approving a question that only the person at the computer should answer
- Getting past the safety gate, the site binding of the vault or the API token

## Known limits

- The check that keeps shell commands away from SeaDive's own files reads the command's text, so a determined script can get around it. `seadive vault init --passphrase-only` keeps the vault key off the computer.
- SeaDive does not sandbox the commands it runs. They have your user account's rights.
- A model can be misled by text on the screen. The safety gate limits the damage; it cannot remove the risk.
