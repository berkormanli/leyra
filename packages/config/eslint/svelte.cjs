module.exports = {
  root: false,
  overrides: [
    {
      files: ["**/*.svelte"],
      env: { browser: true, es2022: true },
      parser: "svelte-eslint-parser",
      parserOptions: {
        parser: {
          ts: "@typescript-eslint/parser"
        },
        extraFileExtensions: [".svelte"],
        ecmaVersion: 2022,
        sourceType: "module"
      },
      plugins: ["svelte", "@typescript-eslint"],
      extends: ["eslint:recommended", "plugin:@typescript-eslint/recommended", "plugin:svelte/recommended"],
      rules: {
        "svelte/no-at-html-tags": "warn"
      }
    },
    {
      files: ["**/*.{ts,js}"],
      env: { es2022: true, node: true, browser: true },
      parser: "@typescript-eslint/parser",
      parserOptions: {
        ecmaVersion: 2022,
        sourceType: "module"
      },
      plugins: ["@typescript-eslint"],
      extends: ["eslint:recommended", "plugin:@typescript-eslint/recommended"]
    }
  ],
  ignorePatterns: ["dist", "build", ".svelte-kit", ".bun"]
};
