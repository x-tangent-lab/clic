# Security Policy

Scope: vulnerability reporting and disclosure timelines for `clic` (Rust core, derive macro, C-ABI bridge, Python bindings, and Mojo bindings).

## Supported Versions

Security fixes are released on the latest `0.x` minor release (and the latest major release once `1.0.0` is tagged).

## Reporting a Vulnerability

**Do not open a public GitHub issue for security vulnerabilities.**

Report vulnerabilities privately through GitHub Security Advisories:

- https://github.com/x-tangent-lab/clic/security/advisories/new

Include as much of the following as you can:
- Affected component and version (Rust crate, C-ABI, Python wheel, or Mojo binding).
- Minimal reproduction input, CLI arguments, environment variables, or config file.
- Impact assessment (secret leak, terminal/TTY safety bypass, memory safety across FFI, path traversal, or panic/DoS).

## Response Timeline

- **Acknowledgement:** within 72 hours.
- **Triage & plan:** within 7 days.
- **Fix & coordinated disclosure:** we coordinate fix release and advisory publication with the reporter before publishing details.
