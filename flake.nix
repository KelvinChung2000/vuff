{
  description = "SystemVerilog formatter, linter and language server";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      inherit (nixpkgs) lib;
      cargoPackage = (lib.importTOML ./Cargo.toml).workspace.package;
      forEachSystem = lib.genAttrs [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
    in
    {
      packages = forEachSystem (system: {
        default = nixpkgs.legacyPackages.${system}.rustPlatform.buildRustPackage {
          pname = "vuff";
          inherit (cargoPackage) version;
          src = self;

          cargoLock = {
            lockFile = ./Cargo.lock;
            allowBuiltinFetchGit = true;
          };
          cargoBuildFlags = [
            "--package"
            "vuff"
          ];
          doCheck = false;

          meta = {
            description = "SystemVerilog formatter, linter and language server";
            homepage = cargoPackage.repository;
            license = with lib.licenses; [
              asl20
              mit
            ];
            mainProgram = "vuff";
          };
        };
      });
    };
}
