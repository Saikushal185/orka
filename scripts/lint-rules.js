// Renderer rules that each encode one recurring review finding.
import path from "node:path";

const textMatchers = new Set([
  "includes",
  "startsWith",
  "endsWith",
  "match",
  "search",
]);
const errorNames = /^(e|err|error|message)$/;

function holdsErrorText(node) {
  if (!node) return false;
  if (node.type === "Identifier") return errorNames.test(node.name);
  if (node.type === "MemberExpression")
    return (
      node.property.type === "Identifier" &&
      /^(error|message)$/.test(node.property.name)
    );
  if (node.type === "LogicalExpression") return holdsErrorText(node.left);
  if (node.type === "ChainExpression") return holdsErrorText(node.expression);
  return (
    node.type === "CallExpression" &&
    node.callee.type === "Identifier" &&
    node.callee.name === "String" &&
    holdsErrorText(node.arguments[0])
  );
}

const noErrorTextMatch = {
  meta: {
    type: "problem",
    schema: [],
    messages: {
      match:
        "Classify this error where it is produced, or in a classifier such as sync-issues.ts. Matching its wording here breaks when the message changes.",
    },
  },
  create(context) {
    return {
      CallExpression(node) {
        const callee = node.callee;
        if (
          callee.type !== "MemberExpression" ||
          callee.property.type !== "Identifier"
        )
          return;
        const name = callee.property.name;
        const tested =
          name === "test" && "regex" in callee.object
            ? node.arguments[0]
            : textMatchers.has(name)
              ? callee.object
              : undefined;
        if (holdsErrorText(tested))
          context.report({ node, messageId: "match" });
      },
    };
  },
};

const noDirectWebLink = {
  meta: {
    type: "problem",
    schema: [],
    messages: {
      open: "The WebView cannot open a browser window. Hand the URL to the native side with open_web_link.",
      target:
        "A link that leaves Orka needs a native handoff and a failure message. Reuse an existing link component.",
    },
  },
  create(context) {
    return {
      "CallExpression[callee.object.name='window'][callee.property.name='open']"(
        node,
      ) {
        context.report({ node, messageId: "open" });
      },
      "JSXAttribute[name.name='target']"(node) {
        context.report({ node, messageId: "target" });
      },
    };
  },
};

const overlayPrimitive =
  /^@radix-ui\/react-(popover|dropdown-menu|context-menu|select)$/;

const noNewOverlayPrimitive = {
  meta: {
    type: "problem",
    schema: [],
    messages: {
      primitive:
        "Reuse an existing menu, popover or select. A new one has to hold while busy, bind to the item clicked and return focus when dismissed.",
    },
  },
  create(context) {
    return {
      ImportDeclaration(node) {
        if (overlayPrimitive.test(node.source.value))
          context.report({ node, messageId: "primitive" });
      },
    };
  },
};

const colorLiteral =
  /^#(?:[0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$|\b(?:rgb|hsl)a?\(/i;

const noColorLiteral = {
  meta: {
    type: "problem",
    schema: [],
    messages: {
      color:
        "Use a design-system token. A literal color misses every consumer when the token changes.",
    },
  },
  create(context) {
    const check = (node, text) => {
      if (colorLiteral.test(text)) context.report({ node, messageId: "color" });
    };
    return {
      Literal(node) {
        if (typeof node.value === "string") check(node, node.value);
      },
      TemplateElement(node) {
        check(node, node.value.cooked ?? "");
      },
    };
  },
};

function area(file) {
  const [, inside] = file.split("/apps/mac/src/");
  if (inside === undefined) return undefined;
  const parts = inside.split("/");
  if (parts[0] === "components") return parts[1];
  return parts.length > 1 ? parts[0] : "app";
}

const featureBoundaries = {
  meta: {
    type: "problem",
    schema: [
      {
        type: "object",
        additionalProperties: { type: "array", items: { type: "string" } },
      },
    ],
    messages: {
      boundary:
        "{{from}} may not import from {{to}}. Move the shared piece down into ui, platform or lib, or add the dependency to featureDependencies in eslint.config.js with a reason.",
    },
  },
  create(context) {
    const from = area(context.filename);
    const allowed = context.options[0]?.[from ?? ""];
    if (!from || !allowed) return {};
    const check = (node, source) => {
      if (typeof source !== "string" || !source.startsWith(".")) return;
      const to = area(path.resolve(path.dirname(context.filename), source));
      if (to && to !== from && !allowed.includes(to))
        context.report({ node, messageId: "boundary", data: { from, to } });
    };
    return {
      ImportDeclaration: (node) => check(node, node.source.value),
      ExportNamedDeclaration: (node) => check(node, node.source?.value),
      ExportAllDeclaration: (node) => check(node, node.source.value),
      ImportExpression: (node) => check(node, node.source.value),
    };
  },
};

export default {
  rules: {
    "no-error-text-match": noErrorTextMatch,
    "no-direct-web-link": noDirectWebLink,
    "no-new-overlay-primitive": noNewOverlayPrimitive,
    "no-color-literal": noColorLiteral,
    "feature-boundaries": featureBoundaries,
  },
};
