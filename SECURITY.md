# Security policy

## Report a vulnerability privately

Go to [GitHub Security Advisories](https://github.com/denbby25/nodeye-server/security/advisories) and select **Report a vulnerability** if available. Otherwise, email [support@nodeye.app](mailto:support@nodeye.app) to arrange a private channel. Keep vulnerability details and fixes out of public issues and pull requests while maintainers investigate.

## What to include

- Server version or commit, installation method, and Agent version if the issue crosses the gRPC connection.
- The affected route or feature, the access or role needed, and what data or operation could be exposed.
- The conditions and steps that let maintainers confirm the issue in a local setup. For a dependency warning, explain how the affected code is used by Nodeye.

Remove enrollment tokens, session cookies, private keys, credentials, and identifying host data from attachments and logs.

## Affected versions and scope

Start with the newest Server build you can test. Tell us the exact version, image digest, or commit where you observed the issue. Choose this repository for issues in the self-hosted console, operator sessions, enrollment, or the Server side of the agent gateway.

## Operating guidance

See the [HTTPS installation guide](docs/installation.md#https) for TLS and reverse proxy configuration.
