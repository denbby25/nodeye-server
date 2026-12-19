# Third-party notices

Nodeye's original code is distributed under [Apache License 2.0](../LICENSE). Third-party code, fonts, and dependencies retain their upstream terms.

- The web console adapts components and theme code from [shadcn-admin](https://github.com/satnaing/shadcn-admin/tree/e16c87f213a5ba5e45964e9b67c792105ec74d26) by Sat Naing. See the [MIT notice](licenses/shadcn-admin.txt).
- The console bundles [Inter](https://github.com/rsms/inter) through `@fontsource-variable/inter`, under the SIL Open Font License 1.1. The package includes the font license.

The container image includes both notices under `/usr/share/doc/nodeye-server/`. Dependencies are identified by [`Cargo.lock`](../Cargo.lock) and [`web/package-lock.json`](../web/package-lock.json).

## Vulnerability scanning

Nodeye Server schedules [vulnerability checks](operation.md#vulnerability-monitoring) and stores reports. The separate Nodeye Agent image runs [Trivy](https://github.com/aquasecurity/trivy) and includes its [Apache 2.0 license](https://github.com/aquasecurity/trivy/blob/v0.77.0/LICENSE) and [Aqua Security notice](https://github.com/aquasecurity/trivy/blob/v0.77.0/NOTICE). The Server image does not bundle Trivy.
