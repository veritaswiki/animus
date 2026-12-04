package i18n

import (
	"reflect"
	"regexp"
	"sort"
	"strings"
	"testing"
)

var fmtVerbRe = regexp.MustCompile(`%(?:%|(?:\[\d+\])?[-+#0 ]*(?:\*|\d+)?(?:\.(?:\*|\d+))?[vTtbcdoOqxXUeEfFgGsp])`)

func extractFormatVerbs(s string) []string {
	matches := fmtVerbRe.FindAllString(s, -1)
	out := make([]string, 0, len(matches))
	for _, m := range matches {
		if m == "%%" {
			continue
		}
		out = append(out, m)
	}
	return out
}

func TestCatalogKeyParityNonEmptyAndFormatPlaceholders(t *testing.T) {
	if len(enCatalog) == 0 {
		t.Fatal("enCatalog must not be empty")
	}

	var missingInZh, extraInZh []string
	for k := range enCatalog {
		if _, ok := zhCNCatalog[k]; !ok {
			missingInZh = append(missingInZh, k)
		}
	}
	for k := range zhCNCatalog {
		if _, ok := enCatalog[k]; !ok {
			extraInZh = append(extraInZh, k)
		}
	}
	sort.Strings(missingInZh)
	sort.Strings(extraInZh)
	if len(missingInZh) > 0 {
		t.Fatalf("zh-CN catalog missing %d key(s): %v", len(missingInZh), missingInZh)
	}
	if len(extraInZh) > 0 {
		t.Fatalf("zh-CN catalog has %d orphan key(s) absent from en: %v", len(extraInZh), extraInZh)
	}

	forbiddenJargon := []string{
		"A2A v1.0.1",
		"TIER 2 UNTRUSTED WEBVIEW",
		"FreeHand",
		"NSRP",
		"NOEMA",
		"NOEMA-CIPHER",
		"TASK_STATE_",
	}

	for _, loc := range SupportedLocales() {
		cat, ok := catalogs[loc]
		if !ok {
			t.Fatalf("supported locale %q missing from catalogs registry", loc)
		}
		for k, v := range cat {
			if strings.TrimSpace(v) == "" {
				t.Errorf("locale %q key %q has empty value", loc, k)
			}
			for _, bad := range forbiddenJargon {
				if strings.Contains(v, bad) {
					t.Errorf("locale %q key %q leaks forbidden engineering jargon %q in %q", loc, k, bad, v)
				}
			}
		}
	}

	// Enforce identical fmt verb count and types across en and zh-CN for every key.
	keys := make([]string, 0, len(enCatalog))
	for k := range enCatalog {
		keys = append(keys, k)
	}
	sort.Strings(keys)

	for _, k := range keys {
		enVerbs := extractFormatVerbs(enCatalog[k])
		zhVerbs := extractFormatVerbs(zhCNCatalog[k])
		if !reflect.DeepEqual(enVerbs, zhVerbs) {
			t.Errorf("placeholder mismatch for key %q: en=%v (%q) vs zh-CN=%v (%q)",
				k, enVerbs, enCatalog[k], zhVerbs, zhCNCatalog[k])
		}
	}
}

func TestDetectAndResolveLocale(t *testing.T) {
	cases := []struct {
		name string
		env  map[string]string
		want Locale
	}{
		{"zh_CN LANG", map[string]string{"LANG": "zh_CN.UTF-8"}, LocaleZhCN},
		{"zh-Hans LC_ALL overrides en LANG", map[string]string{"LC_ALL": "zh-Hans", "LANG": "en_US.UTF-8"}, LocaleZhCN},
		{"en_US LC_ALL overrides zh LANG", map[string]string{"LC_ALL": "en_US.UTF-8", "LANG": "zh_CN.UTF-8"}, LocaleEn},
		{"LC_MESSAGES zh", map[string]string{"LC_MESSAGES": "zh_TW.UTF-8"}, LocaleZhCN},
		{"C.UTF-8 falls through to LANG", map[string]string{"LC_ALL": "C.UTF-8", "LANG": "zh_CN.UTF-8"}, LocaleZhCN},
		{"empty env defaults to en", map[string]string{}, LocaleEn},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got := DetectSystemLocale(func(k string) string { return tc.env[k] })
			if got != tc.want {
				t.Fatalf("DetectSystemLocale(%v) = %q, want %q", tc.env, got, tc.want)
			}
		})
	}

	if got := ResolveLocale(LocaleZhCN, "en-US"); got != LocaleZhCN {
		t.Fatalf("explicit zh-CN preference must win over UI hint, got %q", got)
	}
	if got := ResolveLocale(LocaleEn, "zh-CN"); got != LocaleEn {
		t.Fatalf("explicit en preference must win over UI hint, got %q", got)
	}
	if got := ResolveLocale(LocaleSystem, "zh-Hans-CN"); got != LocaleZhCN {
		t.Fatalf("system preference with zh UI hint = %q, want zh-CN", got)
	}
	if got := ResolveLocale(LocaleSystem, "en-GB"); got != LocaleEn {
		t.Fatalf("system preference with en UI hint = %q, want en", got)
	}
}

func TestTranslationFormattingAndFallback(t *testing.T) {
	if got := T(LocaleEn, "canvas.thinking_done", "3.8s"); got != "Thought for 3.8s" {
		t.Fatalf("unexpected en translation: %q", got)
	}
	if got := T(LocaleZhCN, "canvas.thinking_done", "3.8s"); got != "已思考 3.8s" {
		t.Fatalf("unexpected zh-CN translation: %q", got)
	}
	if got := T(Locale("ja"), "settings.title"); got != "Settings" && got != "设置" {
		t.Fatalf("expected clean fallback for unregistered locale, got %q", got)
	}
	if got := T(LocaleEn, "nonexistent.key"); got != "nonexistent.key" {
		t.Fatalf("missing key fallback = %q, want key itself", got)
	}
}
