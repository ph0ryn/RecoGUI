import { execFileSync } from "node:child_process";

// Check the actual build graph, not just direct manifest dependencies.
for (const name of ["reco-core", "reco-cli"]) {
  const tree = execFileSync(
    "cargo",
    ["tree", "--locked", "--package", name, "--prefix", "none", "--edges", "normal,build"],
    { encoding: "utf8" },
  );
  const forbidden = tree
    .split("\n")
    .filter((line) => /^(?:tauri(?:-|\s)|rfd\s|reco-gui\s)/u.test(line));

  if (forbidden.length > 0) {
    throw new Error(`${name} must not depend on desktop adapters:\n${forbidden.join("\n")}`);
  }

  console.log(`${name}: no Tauri, native dialog, or desktop package dependencies`);
}
