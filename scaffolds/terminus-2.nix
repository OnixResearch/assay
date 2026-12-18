# Packages Harbor's Terminus agent needs inside the sandbox: tmux, which it drives.
# With tmux on PATH it skips its package-manager install, which a Nix sandbox
# cannot run. Recording is turned off in the catalog, so asciinema is not needed
# (nixpkgs ships asciinema 3, which lacks the `rec --stdin` flag Terminus uses).
pkgs: [ pkgs.tmux ]
