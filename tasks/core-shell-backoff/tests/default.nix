# Separate verifier environment for the harbor-bubblewrap backend. The agent's
# /workspace arrives as an artifact; the tests are bundled at /tests.
# Nixpkgs is the nixos-26.05 revision harbor-bubblewrap pins.
{
  pkgs ? import (builtins.fetchTarball {
    url = "https://github.com/NixOS/nixpkgs/archive/26f4107e47e3ad0ffd0db220469ba83b6f6d96e8.tar.gz";
    sha256 = "0k498brrpk3ckn1ldzyg3hzd4inrz9pzy4vbcci38kncsc13191r";
  }) { config = { }; overlays = [ ]; },
}:
let
  tools = pkgs.buildEnv {
    name = "core-shell-backoff-verifier-tools";
    paths = with pkgs; [ bash coreutils findutils gnugrep gawk gnused jq cargo rustc gcc ];
  };
in
pkgs.runCommand "core-shell-backoff-verifier" { } ''
  mkdir -p $out/rootfs
  cp -r ${tools}/bin $out/bin
  cp -r ${./.} $out/rootfs/tests
''
