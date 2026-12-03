// Animus MyGo v0.9.1 dual-channel packaging configuration.
// Zero npm dependencies: evaluated directly by Bun or Node >= 22.6.
//
// Channels (hard-isolated):
//   - stable: Animus     | wiki.veritas.animus     | assets/icon.png     | desktop-v
//   - dev:    Animus Dev | wiki.veritas.animus.dev | assets/icon-dev.png | desktop-dev-v

export default ({ command }: { command: string }) => {
  const rawChannel = (process.env.ANIMUS_CHANNEL ?? "").trim().toLowerCase();
  if (rawChannel !== "" && rawChannel !== "dev" && rawChannel !== "stable") {
    throw new Error(
      `Invalid ANIMUS_CHANNEL=${JSON.stringify(rawChannel)}: expected "dev" or "stable"`
    );
  }

  const isDev = rawChannel === "dev" || (rawChannel === "" && command === "dev");
  const channel = isDev ? "dev" : "stable";
  const version = process.env.ANIMUS_VERSION ?? (isDev ? "0.1.0-dev.1" : "0.1.0");
  const publicKey = (process.env.ANIMUS_UPDATER_PUBLIC_KEY ?? "").trim();

  return {
    name: isDev ? "Animus Dev" : "Animus",
    slug: isDev ? "animus-dev" : "animus",
    identifier: isDev ? "wiki.veritas.animus.dev" : "wiki.veritas.animus",
    version,
    copyright: "© 2026 VeritasWiki",
    license: "MIT OR Apache-2.0",
    icon: isDev ? "assets/icon-dev.png" : "assets/icon.png",
    main: "./cmd/animus-desktop",
    out: isDev ? "dist/dev" : "dist/stable",
    urlSchemes: [isDev ? "animus-dev" : "animus"],
    ...(publicKey
      ? {
          updates: {
            publicKey,
            github: "veritaswiki/animus",
            tagPrefix: isDev ? "desktop-dev-v" : "desktop-v",
            deltas: isDev ? 0 : 3,
            changelog: "../CHANGELOG.md",
          },
        }
      : {}),
    macos: {
      minimumSystemVersion: "13.0",
      dmgTitle: isDev ? "Animus Dev" : "Animus",
      infoPlist: {
        AnimusChannel: channel,
        NSAppTransportSecurity: {
          NSAllowsLocalNetworking: true,
        },
      },
    },
    linux: {
      webview: true,
      maintainer: "VeritasWiki <dev@animus.wiki>",
      comment: isDev
        ? "Animus AI Harness Desktop (Dev Channel)"
        : "Animus AI Harness Desktop",
      categories: ["Development", "Utility"],
    },
  };
};
