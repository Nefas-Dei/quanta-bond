# Copyright 2026 Nefas Dei
# SPDX-License-Identifier: Apache-2.0
#
# NixOS module for Quanta Bond.
#
# Usage (in your own flake):
#
#   {
#     inputs.quanta-bond.url = "github:<owner>/quanta-bond";  # or path:/local/ref
#     outputs = { self, nixpkgs, quanta-bond, ... }: {
#       nixosConfigurations.myhost = nixpkgs.lib.nixosSystem {
#         system = "x86_64-linux";
#         modules = [
#           quanta-bond.nixosModules.default
#           {
#             services.quanta-bond.enable = true;
#             # optional:
#             services.quanta-bond.autoManage = true;
#             services.quanta-bond.conservativeMode = false;
#           }
#         ];
#       };
#     };
#   }
#
# Legacy (non-flake) NixOS: import this file from configuration.nix and set
# the options below; the flake `self` argument is only used for the default
# package, which you can override with services.quanta-bond.package.
self:
{ config, lib, pkgs, ... }:
let
  cfg = config.services.quanta-bond;
  tomlFormat = pkgs.formats.toml { };
in
{
  options.services.quanta-bond = {
    enable = lib.mkEnableOption "Quanta Bond, the automatic MPTCP endpoint manager";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "quanta-bond.packages.\${pkgs.stdenv.hostPlatform.system}.default";
      description = "The quanta-bond package to use.";
    };

    autoManage = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Automatically reconcile MPTCP endpoints (`auto_manage` in
        /etc/quanta-bond/config.toml). Default false: conservative,
        read-only monitoring, matching upstream defaults.
      '';
    };

    conservativeMode = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Conservative mode (`conservative_mode`). Management is enabled when
        autoManage is true OR conservativeMode is false (see
        Config::management_enabled in src/config.rs).
      '';
    };

    interfaceInclude = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Interfaces to include; empty means all eligible interfaces.";
    };

    interfaceExclude = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ "lo" ];
      description = "Interfaces to exclude.";
    };

    ipv4Enabled = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Register IPv4 endpoints.";
    };

    ipv6Enabled = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Register IPv6 endpoints.";
    };

    endpointFlags = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ "subflow" ];
      description = "MPTCP endpoint flags passed to `ip mptcp endpoint add` (e.g. subflow, signal, backup, fullmesh).";
    };

    reconcileIntervalSecs = lib.mkOption {
      type = lib.types.int;
      default = 5;
      description = "How often `quanta-bond watch` re-checks network state, in seconds.";
    };

    logLevel = lib.mkOption {
      type = lib.types.str;
      default = "info";
      description = "Log level written to the generated config (currently advisory; upstream logs to stdout/journal).";
    };

    # --- v0.3 multi-WAN load balancing (off by default) ---
    routingEnabled = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Master gate for v0.3 routing changes (`routing_enabled`). False = never touch ip rules/tables/nftables.";
    };

    routingMode = lib.mkOption {
      type = lib.types.enum [ "conservative" "auto" "failover" ];
      default = "conservative";
      description = "`routing_mode`: conservative (monitor only), auto (distribute per strategy), failover (priority order).";
    };

    strategy = lib.mkOption {
      type = lib.types.enum [ "weighted" "equal" "priority" "latency" "health" ];
      default = "weighted";
      description = "Traffic distribution strategy (`strategy`). Failover mode implies priority.";
    };

    ifaceWeights = lib.mkOption {
      type = lib.types.attrsOf lib.types.int;
      default = { };
      example = { wlan0 = 3; };
      description = "Per-interface weights for the weighted strategy (`iface_weights`).";
    };

    ifacePriorities = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Preference order for priority/failover strategies (`iface_priorities`).";
    };

    probeTargets = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ "1.1.1.1" ];
      description = "Internet probe destinations, pinged bound to each interface (`probe_targets`).";
    };

    probeIntervalSecs = lib.mkOption {
      type = lib.types.int;
      default = 10;
      description = "Health-probe interval in the watch loop (`probe_interval_secs`).";
    };

    probeTimeoutSecs = lib.mkOption {
      type = lib.types.int;
      default = 2;
      description = "Per-ping timeout in seconds (`probe_timeout_secs`).";
    };

    failureThreshold = lib.mkOption {
      type = lib.types.int;
      default = 3;
      description = "Consecutive probe failures before a WAN is excluded (`failure_threshold`).";
    };

    recoveryThreshold = lib.mkOption {
      type = lib.types.int;
      default = 2;
      description = "Consecutive probe successes before a WAN rejoins (`recovery_threshold`).";
    };

    enableMptcpSysctl = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Set boot.kernel.sysctl."net.mptcp.enabled" = "1". Requires a kernel
        built with CONFIG_MPTCP=y (default in recent NixOS kernels).
      '';
    };

    settings = lib.mkOption {
      type = tomlFormat.type;
      default = { };
      description = ''
        Free-form extra/override settings merged into the generated
        /etc/quanta-bond/config.toml. Keys here are written verbatim, so
        use the TOML (snake_case) key names from src/config.rs, e.g.
        auto_manage, conservative_mode. Useful for forward compatibility
        with future config fields.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = cfg.reconcileIntervalSecs > 0;
        message = "services.quanta-bond.reconcileIntervalSecs must be > 0";
      }
      {
        assertion = cfg.probeIntervalSecs > 0 && cfg.probeTimeoutSecs > 0;
        message = "services.quanta-bond.probeIntervalSecs/probeTimeoutSecs must be > 0";
      }
      {
        assertion = cfg.failureThreshold > 0 && cfg.recoveryThreshold > 0;
        message = "services.quanta-bond.failureThreshold/recoveryThreshold must be > 0";
      }
    ];

    boot.kernel.sysctl = lib.mkIf cfg.enableMptcpSysctl {
      "net.mptcp.enabled" = "1";
    };

    # quanta-bond execs these by name at runtime (see src/exec.rs).
    environment.systemPackages =
      [ cfg.package pkgs.iproute2 pkgs.procps ]
      ++ lib.optionals cfg.routingEnabled [ pkgs.nftables pkgs.iputils ]; # ping + nft for v0.3

    # NOTE: keys must be the snake_case TOML names serde expects in
    # src/config.rs (auto_manage, ...), NOT the camelCase option names.
    environment.etc."quanta-bond/config.toml".source = tomlFormat.generate "quanta-bond-config.toml" (
      {
        auto_manage = cfg.autoManage;
        conservative_mode = cfg.conservativeMode;
        interface_include = cfg.interfaceInclude;
        interface_exclude = cfg.interfaceExclude;
        ipv4_enabled = cfg.ipv4Enabled;
        ipv6_enabled = cfg.ipv6Enabled;
        endpoint_flags = cfg.endpointFlags;
        reconcile_interval_secs = cfg.reconcileIntervalSecs;
        log_level = cfg.logLevel;
        routing_enabled = cfg.routingEnabled;
        routing_mode = cfg.routingMode;
        strategy = cfg.strategy;
        iface_weights = cfg.ifaceWeights;
        iface_priorities = cfg.ifacePriorities;
        probe_targets = cfg.probeTargets;
        probe_interval_secs = cfg.probeIntervalSecs;
        probe_timeout_secs = cfg.probeTimeoutSecs;
        failure_threshold = cfg.failureThreshold;
        recovery_threshold = cfg.recoveryThreshold;
      }
      // cfg.settings
    );

    # Mirrors systemd/quanta-bond.service, with NixOS-idiomatic state dir.
    systemd.services.quanta-bond = {
      description = "Quanta Bond network state monitor (MPTCP endpoint management)";
      after = [ "network-online.target" ];
      wants = [ "network-online.target" ];
      wantedBy = [ "multi-user.target" ];

      serviceConfig = {
        Type = "simple";
        ExecStart = "${lib.getExe cfg.package} watch";
        # v0.3.3: remove applied multi-WAN routing on stop/crash so stale
        # fwmark/nft marking never outlives health checking (mirrors
        # systemd/quanta-bond.service). reset-routing is idempotent and
        # only touches quanta-bond-owned state; "-" ignores its failure.
        ExecStopPost = "-${lib.getExe cfg.package} reset-routing";
        Restart = "on-failure";
        RestartSec = 3;
        # Endpoint changes need root/CAP_NET_ADMIN; the service runs as
        # root by default (no User=), hardened as far as that allows.
        ProtectSystem = "full";
        ProtectHome = true;
        PrivateTmp = true;
        StateDirectory = "quanta-bond";
        # PATH for the external tools the binary shells out to.
        Environment = "PATH=/run/current-system/sw/bin:/run/wrappers/bin";
      };
    };
  };
}
