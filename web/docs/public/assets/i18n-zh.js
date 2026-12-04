/**
 * Full Simplified Chinese (zh-CN) catalog aggregator for `animus.wiki`.
 * Used by build/check scripts, `web/app/tests/i18n-parity.test.ts`, and fallback loaders;
 * browsers load only page-scoped chunks dynamically in `site.js` for minimal boot overhead.
 */
import { zhA2aSecRel } from "./i18n/zh-a2a-sec-rel.js";
import { zhArchChannels } from "./i18n/zh-arch-channels.js";
import { zhCommon } from "./i18n/zh-common.js";
import { zhHome } from "./i18n/zh-home.js";
import { zhNoema } from "./i18n/zh-noema.js";
import { zhTbCh01 } from "./i18n/zh-tb-ch01.js";
import { zhTbCh02 } from "./i18n/zh-tb-ch02.js";
import { zhTbCh03 } from "./i18n/zh-tb-ch03.js";
import { zhTbCh04 } from "./i18n/zh-tb-ch04.js";
import { zhTbCh05 } from "./i18n/zh-tb-ch05.js";
import { zhTbCh06 } from "./i18n/zh-tb-ch06.js";
import { zhTbCh07 } from "./i18n/zh-tb-ch07.js";
import { zhTbCh08 } from "./i18n/zh-tb-ch08.js";
import { zhTbIndex } from "./i18n/zh-tb-index.js";

export const docsZh = Object.freeze({
  ...zhCommon,
  ...zhHome,
  ...zhNoema,
  ...zhArchChannels,
  ...zhA2aSecRel,
  ...zhTbIndex,
  ...zhTbCh01,
  ...zhTbCh02,
  ...zhTbCh03,
  ...zhTbCh04,
  ...zhTbCh05,
  ...zhTbCh06,
  ...zhTbCh07,
  ...zhTbCh08,
});
