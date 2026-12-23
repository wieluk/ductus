import { defineConfig } from "vitepress";

// Published to gh-pages/docs/, beside the Flatpak repository in gh-pages/repo/.
export default defineConfig({
  title: "Ductus",
  description: "Documentation for Ductus, handwritten notebooks on Linux, Windows and Android.",
  base: "/ductus/docs/",
  cleanUrls: true,
  srcExclude: ["screenshots/**"],
  themeConfig: {
    sidebar: [
      { text: "Getting started", link: "/getting-started" },
      { text: "Notebooks and pages", link: "/notebooks" },
      { text: "Writing", link: "/writing" },
      { text: "PDFs", link: "/pdf" },
      { text: "Handwriting recognition", link: "/handwriting" },
      { text: "Files, versions and import", link: "/files" },
      { text: "Keyboard shortcuts", link: "/shortcuts" },
    ],
    search: { provider: "local" },
    socialLinks: [{ icon: "github", link: "https://github.com/wieluk/ductus" }],
  },
});
