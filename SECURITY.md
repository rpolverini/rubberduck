# Security

Please report vulnerabilities privately through GitHub's "Report a vulnerability"
(Security tab), not in a public issue.

## Design notes

- Secret keys are stored only in the operating system keychain, never in a file or in logs.
- The webview never supplies local file paths: files are chosen in native dialogs opened
  from Rust, or arrive through the window's drag-and-drop event.
- The UI is served from local files with a strict Content-Security-Policy, and renders
  remote names with `textContent`, never as HTML.
- Credentials come only from what the user types: `~/.aws` and cloud instance metadata are not read.
- Plain `http://` endpoints are accepted only for `localhost`.
