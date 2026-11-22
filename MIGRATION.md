# Migration Guide: v0.1 to v0.2

## Summary

Version 0.2 adds automatic MPTCP endpoint management while preserving the
conservative monitoring behaviour of v0.1.

## Behaviour changes

- `status` now includes discovered interfaces and configuration paths.
- `watch` can reconcile MPTCP endpoints when management is enabled.
- New commands: `config`, `doctor`, `reconcile`.
- A TOML configuration file controls automatic management.
- Endpoint ownership is tracked in `/var/lib/quanta-bond/state.json`.

## Compatibility

- v0.1 was read-only by default. v0.2 remains conservative by default:
  `auto_manage = false` and `conservative_mode = true`.
- Existing MPTCP endpoints are preserved unless Quanta Bond recorded
  ownership of them.
- No routes, DNS, or NetworkManager settings are changed.

## Upgrade steps

1. Rebuild and reinstall: `./install.sh`.
2. Review configuration: `quanta-bond config show`.
3. Optionally enable management in `/etc/quanta-bond/config.toml`.
4. Run `quanta-bond doctor` to verify permissions and MPTCP state.

## Rollback

- Set `auto_manage = false` or `conservative_mode = true`.
- Run `quanta-bond reconcile` to stop further changes.
- Remove the binary and service with `./uninstall.sh`.
- State file removal is optional: `rm -f /var/lib/quanta-bond/state.json`.