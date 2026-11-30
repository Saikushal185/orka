import js from "@eslint/js";
import { defineConfig } from "eslint/config";
import globals from "globals";
import tseslint from "typescript-eslint";
import reactHooks from "eslint-plugin-react-hooks";
import orka from "./scripts/lint-rules.js";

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

const component = (...names) =>
  names.map((name) => `apps/mac/src/components/${name}`);
// Modules whose job is to turn native and service error text into a status.
const errorClassifiers = component(
  "project-invite.ts",
  "sync-issues.ts",
  "sync-panel-model.ts",
  "toast-copy.ts",
);
// Screens that still match error text inline. Remove a file once it calls a classifier.
const unclassifiedErrors = component(
  "governance-dialog.tsx",
  "onboarding/recovery-step.tsx",
  "onboarding/use-onboarding.ts",
  "settings/settings-danger.tsx",
  "settings/settings-members.tsx",
  "settings/settings-modal.tsx",
  "settings/settings-permissions.tsx",
  "sign-in-form.tsx",
  "use-repositories.ts",
);
// Each hands its URL to a native command and reports a failed handoff.
const webLinkOwners = component(
  "desktop-updates.tsx",
  "onboarding-auth-layout.tsx",
  "resource-content.tsx",
);
const overlayOwners = component(
  "desktop-updates.tsx",
  "global-skill-import.tsx",
  "index-access.tsx",
  "index-menus.tsx",
  "item-menu.tsx",
  "permission-select.tsx",
  "project-navigation.tsx",
  "repository-filter.tsx",
  "resource-actions.tsx",
  "sync-menu.tsx",
);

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
    files: ["apps/mac/src/**/*.{ts,tsx}"],
    ignores: ["apps/mac/src/**/*.test.{ts,tsx}"],
    plugins: { orka },
    rules: {
      "orka/no-error-text-match": "error",
      "orka/no-direct-web-link": "error",
      "orka/no-new-overlay-primitive": "error",
      "orka/no-color-literal": "error",
    },
  },
  {
    files: [...errorClassifiers, ...unclassifiedErrors],
    rules: { "orka/no-error-text-match": "off" },
  },
  {
    files: webLinkOwners,
    rules: { "orka/no-direct-web-link": "off" },
  },
  {
    files: overlayOwners,
    rules: { "orka/no-new-overlay-primitive": "off" },
  },
  {
    // Probes CSS relative-color support; the string is not a style.
    files: ["apps/mac/src/components/pierre-diffs-compat.ts"],
    rules: { "orka/no-color-literal": "off" },
  },
  {
    files: ["tests/ui/**/*.ts", "tests/e2e/**/*.ts"],
    languageOptions: { globals: globals.browser },
    // Browser fixtures emulate the native bridge, including deliberately malformed responses.
    rules: { "@typescript-eslint/no-explicit-any": "off" },
  },
);
