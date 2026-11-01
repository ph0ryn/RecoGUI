import react from "@vitejs/plugin-react";
import { defineConfig, lazyPlugins, type ServerOptions } from "vite-plus";

const host = process.env.TAURI_DEV_HOST;
const server: ServerOptions = {
  host: false,
  port: 1420,
  strictPort: true,
  watch: {
    ignored: ["**/src-tauri/**"],
  },
};

if (host !== undefined) {
  server.hmr = {
    host,
    port: 1421,
    protocol: "ws",
  };

  server.host = host;
}

export default defineConfig({
  clearScreen: false,
  fmt: {
    arrowParens: "always",
    bracketSpacing: true,
    endOfLine: "lf",
    ignorePatterns: [
      "package.json",
      "pnpm-*.yaml",
      "*.md",
      "Cargo.toml",
      "pyproject.toml",
      "src/generated/**",
    ],
    insertFinalNewline: true,
    printWidth: 100,
    semi: true,
    singleQuote: false,
    sortImports: {
      groups: [
        ["value-builtin"],
        ["value-external"],
        ["value-internal"],
        ["value-parent", "value-sibling", "value-index"],
        ["type-import"],
        ["unknown"],
      ],
      newlinesBetween: true,
      order: "asc",
    },
    sortPackageJson: false,
    tabWidth: 2,
    trailingComma: "all",
    useTabs: false,
  },
  lint: {
    categories: {
      correctness: "error",
      nursery: "warn",
      pedantic: "off",
      restriction: "off",
      style: "error",
      suspicious: "off",
    },
    env: {
      browser: true,
      node: true,
    },
    ignorePatterns: ["src-tauri/**", "src/generated/**"],
    jsPlugins: [
      {
        name: "@stylistic",
        specifier: import.meta.resolve("@stylistic/eslint-plugin"),
      },
      {
        name: "vite-plus",
        specifier: "vite-plus/oxlint-plugin",
      },
    ],
    options: {
      typeAware: true,
      typeCheck: true,
    },
    plugins: ["typescript"],
    rules: {
      "capitalized-comments": "off",
      "func-style": "off",
      "id-length": "off",
      "max-statements": "off",
      "no-inferrable-types": "off",
      "no-magic-numbers": "off",
      "one-var": ["error", "never"],
      "prefer-destructuring": "off",
      "sort-imports": "off",
      "vite-plus/prefer-vite-plus-imports": "error",

      "@stylistic/no-multiple-empty-lines": [
        "error",
        {
          max: 1,
          maxEOF: 0,
        },
      ],
      "@stylistic/padding-line-between-statements": [
        "error",
        {
          blankLine: "always",
          prev: "*",
          next: ["return", "multiline-expression", "block-like", "try", "throw"],
        },
        {
          blankLine: "always",
          prev: ["multiline-expression", "block-like", "const", "let"],
          next: "*",
        },
        {
          blankLine: "any",
          prev: ["const", "let"],
          next: ["const", "let"],
        },
      ],
    },
    overrides: [
      {
        files: ["vite.config.ts"],
        rules: {
          "sort-keys": "off",
        },
      },
    ],
  },
  plugins: lazyPlugins(() => [react()]),
  server,
  staged: {
    "**/!(package).json": "vp fmt",
    "**/Cargo.toml": () => "cargo metadata --no-deps --format-version 1",
    "*.config.ts": "vp fmt",
    "*.mjs": "vp fmt",
    "*.{css,html}": "vp fmt",
    "package.json": "sort-package-json",
    "protocol/**/*.json": "vp fmt",
    "src/**/*.{ts,tsx}": ["vp fmt", "vp lint --fix"],
    "{src-tauri,crates,apps}/**/*.rs": "rustfmt --edition 2024 --config skip_children=true",
    "{tsconfig,tsconfig.node}.json": "vp fmt",
  },
  test: { include: ["src/**/*.test.{ts,tsx}"] },
});
