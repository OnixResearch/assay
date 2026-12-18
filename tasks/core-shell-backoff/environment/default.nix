# Task environment for the harbor-bubblewrap backend: tools for the agent, the
# reference solution and the verifier, plus the task workspace at /workspace.
# `assay compile` renames this file to task.nix and passes the scaffold's packages
# as `extraPackages`, a function from pkgs to a list.
# Nixpkgs is the nixos-26.05 revision harbor-bubblewrap pins.
{
  pkgs ? import (builtins.fetchTarball {
    url = "https://github.com/NixOS/nixpkgs/archive/26f4107e47e3ad0ffd0db220469ba83b6f6d96e8.tar.gz";
    sha256 = "0k498brrpk3ckn1ldzyg3hzd4inrz9pzy4vbcci38kncsc13191r";
  }) { config = { }; overlays = [ ]; },
  extraPackages ? (_pkgs: [ ]),
}:
let
  tools = pkgs.buildEnv {
    name = "core-shell-backoff-tools";
    paths = with pkgs; [ bash coreutils findutils gnugrep gawk gnused jq cargo rustc gcc ] ++ extraPackages pkgs;
  };
in
pkgs.runCommand "core-shell-backoff-environment" { } ''
  mkdir -p $out/rootfs
  cp -r ${tools}/bin $out/bin
  cp -r ${./workspace} $out/rootfs/workspace
  chmod -R u+w $out/rootfs/workspace
''
