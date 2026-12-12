{
  description = "Quanta Bond - automatic MPTCP endpoint manager for Linux (roadmap: multi-WAN bonding, see GUIDE.md)";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";
  };

  outputs =
    { self, nixpkgs }:
    let
      inherit (nixpkgs) lib;
      systems = lib.systems.flakeExposed;
      forAllSystems = lib.genAttrs systems (system: nixpkgs.legacyPackages.${system});

      # The Rust package. Version is kept in Cargo.toml as the single source
      # of truth for downstream consumers that read it; here it is duplicated
      # because the flake must be evaluable without parsing TOML at eval time.
      mkQuantaBond =
        pkgs:
        pkgs.rustPlatform.buildRustPackage {
          pname = "quanta-bond";
          version = "0.3.3";

          src = self;
          cargoLock.lockFile = ./Cargo.lock;

          # Runtime tools the binary shells out to (nmcli, ip, sysctl, ping,
          # nft, id, timeout, getent). They are NOT linked in - the binary
          # execs them by name - so the installed binary is wrapped with this
          # PATH prefix. Without the wrapper, `nix run . -- routing apply`
          # (and especially `sudo nix run . ...`, where sudo resets PATH)
          # fails with "Could not run nft/ip/..." errors.
          nativeBuildInputs = [
            pkgs.installShellFiles
            pkgs.makeWrapper
          ];

          postInstall = ''
            installManPage man/quanta-bond.1
            install -Dm644 GUIDE.md $out/share/doc/quanta-bond/GUIDE.md
            wrapProgram $out/bin/quanta-bond --prefix PATH : ${
              lib.makeBinPath (
                with pkgs;
                [
                  iproute2
                  procps
                  iputils
                  nftables
                  networkmanager
                  coreutils
                  glibc
                ]
              )
            }
          '';

          meta = {
            description = "Automatic MPTCP endpoint manager for Linux";
            homepage = "https://github.com/Nefas-Dei/quanta-bond";
            license = lib.licenses.asl20; # Apache-2.0 (nixpkgs name; there is no `apache2` attr)
            mainProgram = "quanta-bond";
            platforms = lib.platforms.linux;
          };
        };
    in
    {
      packages = lib.mapAttrs (system: pkgs: {
        default = mkQuantaBond pkgs;
        quanta-bond = mkQuantaBond pkgs;
      }) forAllSystems;

      apps = lib.mapAttrs (system: pkgs: {
        default = {
          type = "app";
          program = lib.getExe self.packages.${system}.default;
        };
      }) forAllSystems;

      # NixOS module:  services.quanta-bond.enable = true;
      nixosModules = rec {
        quanta-bond = import ./nix/nixos-module.nix self;
        default = quanta-bond;
      };

      # Home Manager module (binary only; the daemon is a system service,
      # but this lets hm users put quanta-bond on PATH without root).
      homeModules = rec {
        quanta-bond =
          { config, lib, pkgs, ... }:
          let
            cfg = config.services.quanta-bond;
          in
          {
            options.services.quanta-bond = {
              enable = lib.mkEnableOption "Quanta Bond (installs the quanta-bond binary)";
              package = lib.mkOption {
                type = lib.types.package;
                default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
                description = "The quanta-bond package to install.";
              };
            };
            config = lib.mkIf cfg.enable {
              home.packages = [ cfg.package ];
            };
          };
        default = quanta-bond;
      };

      devShells = lib.mapAttrs (system: pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            rust-analyzer
            clippy
            rustfmt
            pkg-config
            # Runtime tools quanta-bond shells out to, for local testing:
            iproute2
            procps
            networkmanager
            nftables
            iputils
          ];
          shellHook = ''
            echo "quanta-bond dev shell - try: cargo test && cargo run -- status"
          '';
        };
      }) forAllSystems;

      formatter = lib.mapAttrs (
        system: pkgs: pkgs.writeShellApplication { name = "fmt"; runtimeInputs = [ pkgs.nixfmt ]; text = ''exec nixfmt "$@"''; }
      ) forAllSystems;

      checks =
        lib.mapAttrs
          (system: pkgs:
            let
              # Forces full evaluation of the NixOS module (no VM build).
              # The check derivation's content depends on evaluated module
              # values, so `nix flake check` / building this check fails if
              # the module stops evaluating or its contract changes.
              evaluated = (lib.nixosSystem {
                inherit system;
                modules = [
                  self.nixosModules.quanta-bond
                  {
                    services.quanta-bond.enable = true;
                    services.quanta-bond.autoManage = true;
                    services.quanta-bond.conservativeMode = false;
                    system.stateVersion = "26.05";
                  }
                ];
              }).config;
              ok =
                evaluated.services.quanta-bond.enable
                && evaluated.boot.kernel.sysctl."net.mptcp.enabled" == "1"
                && lib.hasSuffix "quanta-bond watch" evaluated.systemd.services.quanta-bond.serviceConfig.ExecStart
                # v0.3.3: stop must clean up applied routing (stale marking).
                && lib.hasSuffix "reset-routing" evaluated.systemd.services.quanta-bond.serviceConfig.ExecStopPost
                # Force evaluation of the generated /etc config (all options).
                && evaluated.environment.etc."quanta-bond/config.toml".source != null;
            in
            {
              package = self.packages.${system}.default;
              nixos-module-eval = pkgs.writeText "quanta-bond-module-eval" (
                if ok then "ok\n" else throw "quanta-bond NixOS module evaluation assertion failed"
              );
            })
          forAllSystems;
    };
}
