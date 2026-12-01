import js from "@eslint/js";
import { defineConfig } from "eslint/config";
import globals from "globals";
import tseslint from "typescript-eslint";
import reactHooks from "eslint-plugin-react-hooks";
import orka from "./scripts/lint-rules.js";

// Onboarding is a full-screen sequence rather than a dialog.
const dialogOwners = [
  "apps/mac/src/components/ui/modal.tsx",
  "apps/mac/src/components/onboarding/**",
];
const dialogImport = {
  name: "@radix-ui/react-dialog",
  message:
    "Use Modal or Drawer from components/ui/modal.js so every dialog shares one frame.",
};
// Usage delivery sits below the bridge, which records through it. Tests import the mock.
const bridgeOwners = [
  "apps/mac/src/components/platform/product-command.ts",
  "apps/mac/src/components/platform/desktop-usage.tsx",
  "apps/mac/src/**/*.test.{ts,tsx}",
];
const bridgeImport = {
  name: "@tauri-apps/api/core",
  importNames: ["invoke"],
  message:
    "Use invoke from components/platform/product-command.js so command names are checked and outcomes are recorded once.",
};

const component = (...names) =>
  names.map((name) => `apps/mac/src/components/${name}`);
// Modules whose job is to turn native and service error text into a status.
const errorClassifiers = component(
  "projects/project-invite.ts",
  "sync/sync-issues.ts",
  "sync/sync-panel-model.ts",
  "ui/toast-copy.ts",
);
// Screens that still match error text inline. Remove a file once it calls a classifier.
const unclassifiedErrors = component(
  "access/governance-dialog.tsx",
  "onboarding/recovery-step.tsx",
  "onboarding/use-onboarding.ts",
  "settings/settings-danger.tsx",
  "settings/settings-members.tsx",
  "settings/settings-modal.tsx",
  "settings/settings-permissions.tsx",
  "account/sign-in-form.tsx",
  "projects/use-repositories.ts",
);
// Each hands its URL to a native command and reports a failed handoff.
const webLinkOwners = component(
  "updates/desktop-updates.tsx",
  "account/onboarding-auth-layout.tsx",
  "reader/resource-content.tsx",
);
const overlayOwners = component(
  "updates/desktop-updates.tsx",
  "skills/global-skill-import.tsx",
  "library/index-access.tsx",
  "library/index-menus.tsx",
  "ui/item-menu.tsx",
  "access/permission-select.tsx",
  "workspace/project-navigation.tsx",
  "projects/repository-filter.tsx",
  "library/resource-actions.tsx",
  "sync/sync-menu.tsx",
);

// What each renderer folder may import, besides itself. The first four are layers:
// nothing in them may reach up into a feature. The rest record today's feature
// dependencies so a new one is a deliberate edit here.
const shared = ["app", "hooks", "lib", "platform", "ui"];
const featureDependencies = {
  lib: ["app"],
  hooks: ["app", "lib"],
  platform: ["app", "lib"],
  // loading-region clears permission drafts when a scope changes.
  ui: ["app", "hooks", "lib", "platform", "settings"],
  connectors: shared,
  dev: shared,
  "menu-bar": shared,
  updates: shared,
  account: [...shared, "projects"],
  access: [...shared, "library", "projects", "reader", "sharing", "workspace"],
  env: [...shared, "access", "library", "projects"],
  library: [
    ...shared,
    "access",
    "projects",
    "reader",
    "sessions",
    "sharing",
    "skills",
    "sync",
  ],
  onboarding: [...shared, "access", "account", "projects", "sync"],
  projects: [...shared, "access", "library", "sync", "workspace"],
  reader: [
    ...shared,
    "access",
    "library",
    "projects",
    "sessions",
    "skills",
    "sync",
  ],
  sessions: [...shared, "access", "library", "projects", "reader", "skills"],
  settings: [
    ...shared,
    "access",
    "account",
    "connectors",
    "library",
    "onboarding",
    "projects",
    "sharing",
    "sync",
    "updates",
    "workspace",
  ],
  sharing: [
    ...shared,
    "access",
    "library",
    "projects",
    "reader",
    "skills",
    "sync",
  ],
  skills: [
    ...shared,
    "access",
    "library",
    "projects",
    "reader",
    "sharing",
    "sync",
  ],
  sync: [...shared, "access", "library", "projects", "workspace"],
  workspace: [...shared, "access", "library", "sessions", "skills", "sync"],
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
    files: ["apps/mac/src/**/*.{ts,tsx}"],
    ignores: ["apps/mac/src/**/*.test.{ts,tsx}"],
    plugins: { orka },
    rules: {
      "orka/no-error-text-match": "error",
      "orka/no-direct-web-link": "error",
      "orka/no-new-overlay-primitive": "error",
      "orka/no-color-literal": "error",
      "orka/feature-boundaries": ["error", featureDependencies],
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
    files: ["apps/mac/src/components/reader/pierre-diffs-compat.ts"],
    rules: { "orka/no-color-literal": "off" },
  },
  {
    files: ["tests/ui/**/*.ts", "tests/e2e/**/*.ts"],
    languageOptions: { globals: globals.browser },
    // Browser fixtures emulate the native bridge, including deliberately malformed responses.
    rules: { "@typescript-eslint/no-explicit-any": "off" },
  },
);
