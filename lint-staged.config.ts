import type { Configuration } from "lint-staged";

const config = {
  "**/!(package).json": "pnpm oxfmt",
  "**/Cargo.toml": () => "cargo metadata --no-deps --format-version 1",
  "*.config.ts": "oxfmt",
  "*.mjs": ["oxfmt", "eslint --fix"],
  "*.{css,html}": "oxfmt",
  "package.json": "sort-package-json",
  "protocol/**/*.json": "oxfmt",
  "src/**/*.{ts,tsx}": ["oxfmt", "eslint --fix", "oxlint --type-aware --type-check --fix"],
  "{src-tauri,crates,apps}/**/*.rs": "rustfmt --edition 2024 --config skip_children=true",
  "{tsconfig,tsconfig.node}.json": "oxfmt",
} satisfies Configuration;

export default config;
