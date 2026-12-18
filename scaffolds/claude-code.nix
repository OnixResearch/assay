# Packages Claude Code needs inside the sandbox. Harbor's claude-code agent skips
# its npm/curl installer when `claude` is already on PATH, which the Nix sandbox
# requires because it has no package manager. claude-code is unfree, so it comes
# from the same nixpkgs source with allowUnfree set for this package set only.
pkgs:
let
  unfree = import pkgs.path {
    inherit (pkgs.stdenv.hostPlatform) system;
    config.allowUnfree = true;
  };
in
[
  unfree.claude-code
  pkgs.nodejs
  pkgs.procps
  pkgs.gnutar
  pkgs.gzip
  pkgs.cacert
]
