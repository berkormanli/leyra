/** Root ESLint config (§10 Code style); app folders extend the shared presets in packages/config/eslint. */
module.exports = {
  root: true,
  extends: ["./packages/config/eslint/base.cjs"],
  ignorePatterns: ["node_modules", "build", ".svelte-kit", "dist", "**/*.config.*", "scripts/**"]
};
