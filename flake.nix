{
  description = "Per-ear relative listening test and EasyEffects output EQ";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/23bf3288d87fd6d46b0f2ef6e7050b770839f5d6";

  outputs = { nixpkgs, ... }:
    let
      # UNVERIFIED on aarch64-linux hardware. Both systems evaluate on x86_64-linux.
      each = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ];
    in {
      packages = each (system:
        let pkgs = nixpkgs.legacyPackages.${system}; in {
          default = pkgs.rustPlatform.buildRustPackage {
            pname = "adaptsound";
            version = "0.1.1";
            src = pkgs.lib.fileset.toSource {
              root = ./.;
              fileset = pkgs.lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./src ];
            };
            cargoLock.lockFile = ./Cargo.lock;
            nativeBuildInputs = [ pkgs.makeWrapper ];
            postInstall = ''
              wrapProgram "$out/bin/adaptsound" \
                --suffix PATH : ${pkgs.lib.makeBinPath [ pkgs.coreutils pkgs.pipewire pkgs.wireplumber ]}
            '';
            meta.mainProgram = "adaptsound";
          };
        });
      devShells = each (system:
        let pkgs = nixpkgs.legacyPackages.${system}; in {
          default = pkgs.mkShell { packages = with pkgs; [ cargo rustc rustfmt clippy ]; };
        });
    };
}
