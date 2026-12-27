import { defineConfig } from "vitepress";

export default defineConfig({
  title: "react-native-extended",
  description:
    "Sandboxed .zip extensions with SHA-256 verified assets and isolated WebAssembly functions for React Native (iOS, Android, Web).",
  lang: "en-US",
  base: "/react-native-extended/",
  lastUpdated: true,
  cleanUrls: true,
  ignoreDeadLinks: [/\.schema\.json$/],
  markdown: {
    config(md) {
      const defaultRender =
        md.renderer.rules.code_inline ??
        ((tokens, idx, options, _env, self) => self.renderToken(tokens, idx, options));
      md.renderer.rules.code_inline = (tokens, idx, options, env, self) => {
        const token = tokens[idx];
        if (token && token.content.includes("{{")) {
          token.attrSet("v-pre", "");
        }
        return defaultRender(tokens, idx, options, env, self);
      };
    },
  },
  head: [["link", { rel: "icon", type: "image/svg+xml", href: "/react-native-extended/icon.svg" }]],
  themeConfig: {
    logo: "/icon.svg",
    search: {
      provider: "local",
    },
    nav: [
      { text: "Guide", link: "/guide/getting-started" },
      {
        text: "Platforms",
        items: [
          { text: "iOS & Android (New Arch)", link: "/guide/setup-ios-android" },
          { text: "Web (react-native-web)", link: "/guide/setup-web" },
        ],
      },
      { text: "Reference", link: "/reference/api" },
      { text: "Specifications", link: "/spec/README" },
    ],
    sidebar: [
      {
        text: "Introduction",
        items: [
          { text: "Getting Started", link: "/guide/getting-started" },
          { text: "Core Concepts", link: "/guide/core-concepts" },
        ],
      },
      {
        text: "React Native Integration",
        items: [
          { text: "iOS & Android Setup", link: "/guide/setup-ios-android" },
          { text: "Web Setup", link: "/guide/setup-web" },
          { text: "Installing & Lifecycle", link: "/guide/installing-and-lifecycle" },
          { text: "Assets & WASM Functions", link: "/guide/assets-and-wasm" },
          {
            text: "Host Functions & Permissions",
            link: "/guide/host-functions-and-permissions",
          },
          { text: "Presets & Security", link: "/guide/security-and-presets" },
          { text: "Remote Repositories", link: "/guide/remote-repositories" },
        ],
      },
      {
        text: "Authoring Extensions",
        items: [{ text: "Building Extensions", link: "/guide/building-extensions" }],
      },
      {
        text: "Reference",
        items: [
          { text: "TypeScript API", link: "/reference/api" },
          { text: "CLI Reference", link: "/reference/cli" },
          { text: "Error Handling", link: "/reference/errors" },
        ],
      },
      {
        text: "Specifications",
        items: [
          { text: "Overview", link: "/spec/README" },
          { text: "ABI v1", link: "/spec/abi" },
          { text: "Error Catalog", link: "/spec/errors" },
          { text: "Presets Matrix", link: "/spec/presets" },
        ],
      },
    ],
    socialLinks: [{ icon: "github", link: "https://github.com/IsmaCortGtz/react-native-extended" }],
    editLink: {
      pattern: "https://github.com/IsmaCortGtz/react-native-extended/edit/main/docs/:path",
      text: "Edit this page on GitHub",
    },
    footer: {
      message: "Released under the MIT License.",
      copyright: "Copyright © 2026 IsmaCortGtz",
    },
  },
});
