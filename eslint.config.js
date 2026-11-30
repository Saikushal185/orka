import js from "@eslint/js";
import { defineConfig } from "eslint/config";
import globals from "globals";
import tseslint from "typescript-eslint";
import reactHooks from "eslint-plugin-react-hooks";

// Onboarding is a full-screen sequence rather than a dialog.
const dialogOwners = [
  "apps/mac/src/components/modal.tsx",
  "apps/mac/src/components/onboarding/**",
];
const dialogImport = {
  name: "@radix-ui/react-dialog",
  message:
    "Use Modal or Drawer from components/modal.js so every dialog shares one frame.",
};
// Usage delivery sits below the bridge, which records through it. Tests import the mock.
const bridgeOwners = [
  "apps/mac/src/components/product-command.ts",
  "apps/mac/src/components/desktop-usage.tsx",
  "apps/mac/src/**/*.test.{ts,tsx}",
];
const bridgeImport = {
  name: "@tauri-apps/api/core",
  importNames: ["invoke"],
  message:
    "Use invoke from components/product-command.js so command names are checked and outcomes are recorded once.",
};

export default defineConfig(
  {
    ignores: [
      "**/node_modules/**",
      "**/dist/**",
      "**/target/**",
      "**/gen/**",
      "artifacts/**",
      ".runtime/**",
      // The backend has its own dependency graph, TypeScript project and lint command.
      "server/**",
      ".agents/skills/fluid-functionalism/**",
      ".claude/skills/fluid-functionalism/**",
    ],
  },
  {
    files: ["**/*.{js,mjs,cjs,ts,tsx}"],
    extends: [js.configs.recommended],
    languageOptions: { globals: globals.node },
  },
  {
    files: ["**/*.{ts,tsx}"],
    extends: [tseslint.configs.recommended],
    languageOptions: {
      parserOptions: {
        projectService: true,
        tsconfigRootDir: import.meta.dirname,
      },
    },
    rules: {
      "@typescript-eslint/no-floating-promises": "error",
      "@typescript-eslint/no-misused-promises": "error",
    },
  },
  {
    files: ["apps/mac/src/**/*.{ts,tsx}"],
    languageOptions: { globals: globals.browser },
    plugins: { "react-hooks": reactHooks },
    rules: {
      "react-hooks/rules-of-hooks": "error",
      "react-hooks/exhaustive-deps": "error",
    },
  },
  {
    files: ["apps/mac/src/**/*.{ts,tsx}"],
    ignores: [...dialogOwners, ...bridgeOwners],
    rules: {
      "no-restricted-imports": [
        "error",
        { paths: [dialogImport, bridgeImport] },
      ],
    },
  },
  {
    files: dialogOwners,
    ignores: bridgeOwners,
    rules: { "no-restricted-imports": ["error", { paths: [bridgeImport] }] },
  },
  {
    files: bridgeOwners,
    ignores: dialogOwners,
    rules: { "no-restricted-imports": ["error", { paths: [dialogImport] }] },
  },
  {
    files: ["tests/ui/**/*.ts", "tests/e2e/**/*.ts"],
    languageOptions: { globals: globals.browser },
    // Browser fixtures emulate the native bridge, including deliberately malformed responses.
    rules: { "@typescript-eslint/no-explicit-any": "off" },
  },
);
