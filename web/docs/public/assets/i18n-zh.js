/**
 * On-demand Simplified Chinese (zh-CN) catalog aggregator for `animus.wiki`.
 * Loaded lazily via dynamic `import("./i18n-zh.js")` only when Chinese is active.
 * Modularized by page group to keep every file concise (<= 750 LOC).
 */
import { zhA2aSecRel } from "./i18n/zh-a2a-sec-rel.js";
import { zhArchChannels } from "./i18n/zh-arch-channels.js";
import { zhCommon } from "./i18n/zh-common.js";
import { zhHome } from "./i18n/zh-home.js";
import { zhNoema } from "./i18n/zh-noema.js";

export const docsZh = Object.freeze({
  ...zhCommon,
  ...zhHome,
  ...zhNoema,
  ...zhArchChannels,
  ...zhA2aSecRel,
});
