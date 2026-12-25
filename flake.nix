{
  description = "Ratspace fork: a terminal-first Wayland desktop with spaces, remote machines and agent awareness";

  inputs.nixpkgs.url = "github:nixos/nixpkgs/nixos-unstable";

  outputs = {
    self,
    nixpkgs,
  }: let
    inherit (nixpkgs) lib;
    systems = ["x86_64-linux" "aarch64-linux"];
    forAllSystems = f: lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    version = "0.2.0-fork-${self.shortRev or self.dirtyShortRev or "dirty"}";

    # Only the files Cargo needs, so docs and website edits don't rebuild.
    src = lib.fileset.toSource {
      root = ./.;
      fileset = lib.fileset.unions [
        ./Cargo.toml
        ./Cargo.lock
        ./crates
      ];
    };

    nativeLibs = pkgs: [
      pkgs.fontconfig
      pkgs.libgbm
      pkgs.libinput
      pkgs.seatd
      pkgs.systemd
      pkgs.wayland
      pkgs.libxkbcommon
      pkgs.sqlite
    ];

    ratspaceFor = pkgs:
      pkgs.rustPlatform.buildRustPackage {
        pname = "ratspace";
        inherit src version;
        cargoLock.lockFile = ./Cargo.lock;
        buildFeatures = ["tty"];
        nativeBuildInputs = [pkgs.pkg-config];
        buildInputs = nativeLibs pkgs;
        # The tests spawn git and touch the home directory.
        doCheck = false;
        meta = {
          description = "Terminal-first Wayland desktop with a built-in multiplexer";
          homepage = "https://github.com/orhun/ratspace";
          license = with lib.licenses; [mit asl20];
          mainProgram = "ratspace";
          platforms = lib.platforms.linux;
        };
      };

    # Builds a native component from one Rust file against the component SDK,
    # reusing the workspace's Cargo.lock:
    #   ratspace.lib.buildComponent pkgs { name = "my-component"; file = ./my-component.rs; }
    buildComponent = pkgs: {
      name,
      file,
    }:
      pkgs.rustPlatform.buildRustPackage {
        pname = name;
        inherit src version;
        cargoLock.lockFile = ./Cargo.lock;
        postPatch = "cp ${file} crates/ratspace-component/examples/${name}.rs";
        cargoBuildFlags = ["-p" "ratspace-component" "--example" name];
        doCheck = false;
        installPhase = ''
          runHook preInstall
          install -Dm755 "$(find target -path '*/release/examples/${name}' -type f | head -1)" $out/bin/${name}
          runHook postInstall
        '';
        meta.mainProgram = name;
      };

    # Starts Ratspace on the current VT as a desktop session: the XDG session
    # variables, the user manager's environment for portals and services, and
    # the log in the journal (journalctl -t ratspace).
    sessionFor = pkgs: ratspace:
      pkgs.writeShellApplication {
        name = "ratspace-session";
        runtimeInputs = [ratspace pkgs.systemd];
        text = ''
          export XDG_CURRENT_DESKTOP=ratspace XDG_SESSION_DESKTOP=ratspace XDG_SESSION_TYPE=wayland
          systemctl --user import-environment XDG_CURRENT_DESKTOP XDG_SESSION_DESKTOP XDG_SESSION_TYPE 2>/dev/null || true
          status=0
          systemd-cat --identifier=ratspace ratspace --tty "$@" || status=$?
          systemctl --user unset-environment WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_DESKTOP 2>/dev/null || true
          exit "$status"
        '';
      };
  in {
    lib = {inherit buildComponent;};

    overlays.default = final: _prev: {
      ratspace = ratspaceFor final;
      ratspace-session = sessionFor final final.ratspace;
    };

    packages = forAllSystems (pkgs: let
      ratspace = ratspaceFor pkgs;
    in {
      inherit ratspace;
      ratspace-session = sessionFor pkgs ratspace;
      default = ratspace;
    });

    nixosModules.default = {
      config,
      lib,
      pkgs,
      ...
    }: let
      cfg = config.programs.ratspace;
      sessionEntry =
        (pkgs.writeTextDir "share/wayland-sessions/ratspace.desktop" ''
          [Desktop Entry]
          Name=Ratspace
          Comment=Terminal-first desktop with a built-in multiplexer
          Exec=${lib.getExe cfg.sessionPackage}
          Type=Application
          DesktopNames=ratspace
        '')
        .overrideAttrs {passthru.providedSessions = ["ratspace"];};
    in {
      options.programs.ratspace = {
        enable = lib.mkEnableOption "the Ratspace desktop";
        package = lib.mkOption {
          type = lib.types.package;
          default = self.packages.${pkgs.stdenv.hostPlatform.system}.ratspace;
          defaultText = lib.literalExpression "ratspace.packages.\${system}.ratspace";
          description = "The Ratspace package.";
        };
        sessionPackage = lib.mkOption {
          type = lib.types.package;
          default = sessionFor pkgs cfg.package;
          defaultText = lib.literalExpression "ratspace-session around cfg.package";
          description = "The command the display manager runs to start the session. Wrap it to add environment or config.";
        };
        displayManagerSession = lib.mkOption {
          type = lib.types.bool;
          default = true;
          description = "Whether to offer Ratspace as a Wayland session in the display manager.";
        };
      };

      config = lib.mkIf cfg.enable {
        environment.systemPackages = [cfg.package];
        services.displayManager.sessionPackages = lib.mkIf cfg.displayManagerSession [sessionEntry];
        hardware.graphics.enable = lib.mkDefault true;
      };
    };

    devShells = forAllSystems (pkgs: {
      default = pkgs.mkShell {
        inputsFrom = [(ratspaceFor pkgs)];
        packages = [
          pkgs.cargo
          pkgs.rustc
          pkgs.clippy
          pkgs.rustfmt
          pkgs.rust-analyzer
        ];
        LD_LIBRARY_PATH = lib.makeLibraryPath (nativeLibs pkgs);
      };
    });

    formatter = forAllSystems (pkgs: pkgs.alejandra);
  };
}
