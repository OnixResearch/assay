{
  description = "assay: composable model benchmarks over Harbor, authored in Nickel";

  # The same nixos-26.05 revision the task environments and harbor-bubblewrap pin.
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/26f4107e47e3ad0ffd0db220469ba83b6f6d96e8";

  outputs =
    { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAll (pkgs: {
        default = pkgs.rustPlatform.buildRustPackage {
          pname = "assay";
          version = "0.1.0";
          src = self;
          cargoLock.lockFile = ./Cargo.lock;
          cargoBuildFlags = [ "-p" "assay" ];
          nativeCheckInputs = [ pkgs.nickel ];
        };
      });

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ cargo rustc clippy rustfmt nickel jq bubblewrap ];
        };
      });

      checks = forAll (pkgs: {
        build = self.packages.${pkgs.system}.default;
        catalog = pkgs.runCommand "assay-catalog-check" { nativeBuildInputs = [ pkgs.nickel ]; } ''
          nickel export --format json ${self}/catalog/catalog.ncl > $out
        '';
      });
    };
}
