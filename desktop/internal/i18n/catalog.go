// Package i18n provides a zero-dependency, compile-time checked bilingual
// localization engine for Animus Desktop.
//
// It supports System auto-detection (LC_ALL / LC_MESSAGES / LANG + UI locale
// hint), Simplified Chinese ("zh-CN"), and English ("en"), and is structured
// as an extensible locale catalog registry ready for ja / ko / es additions.
package i18n

import (
	"fmt"
	"os"
	"strings"
)

// Locale identifies a UI locale preference or concrete catalog tag.
type Locale string

const (
	LocaleSystem Locale = "system"
	LocaleZhCN   Locale = "zh-CN"
	LocaleEn     Locale = "en"
)

// catalogs maps concrete BCP 47 locale tags to their message dictionaries.
// Adding future locales (e.g. ja, ko, es) only requires registering a map here.
var catalogs = map[Locale]map[string]string{
	LocaleEn:   enCatalog,
	LocaleZhCN: zhCNCatalog,
}

// SupportedLocales returns the concrete message catalogs shipped in this build.
func SupportedLocales() []Locale {
	return []Locale{LocaleZhCN, LocaleEn}
}

// SupportedPreferences returns all user-selectable locale preference values.
func SupportedPreferences() []Locale {
	return []Locale{LocaleSystem, LocaleZhCN, LocaleEn}
}

// NormalizeTag maps arbitrary OS / BCP 47 / POSIX locale strings (e.g.
// "zh_CN.UTF-8", "zh-Hans", "en_US.UTF-8", "C") to a supported concrete Locale.
func NormalizeTag(raw string) Locale {
	cleaned := strings.ToLower(strings.TrimSpace(raw))
	if cleaned == "" || cleaned == "c" || cleaned == "posix" {
		return LocaleEn
	}
	cleaned = strings.ReplaceAll(cleaned, "_", "-")
	if strings.HasPrefix(cleaned, "zh") {
		return LocaleZhCN
	}
	if strings.HasPrefix(cleaned, "en") {
		return LocaleEn
	}
	return LocaleEn
}

// DetectSystemLocale inspects POSIX locale environment variables in standard
// precedence order (LC_ALL -> LC_MESSAGES -> LANG) using lookup.
// If lookup is nil, os.Getenv is used.
func DetectSystemLocale(lookup func(string) string) Locale {
	if lookup == nil {
		lookup = os.Getenv
	}
	for _, key := range []string{"LC_ALL", "LC_MESSAGES", "LANG"} {
		v := strings.TrimSpace(lookup(key))
		if v == "" {
			continue
		}
		lower := strings.ToLower(v)
		if lower == "c" || lower == "posix" || strings.HasPrefix(lower, "c.") {
			continue
		}
		return NormalizeTag(v)
	}
	return LocaleEn
}

// ResolveLocale resolves a user preference ("system" | "zh-CN" | "en") into a
// concrete shipped Locale using an optional UI runtime locale hint and OS env.
func ResolveLocale(pref Locale, uiHint string) Locale {
	switch pref {
	case LocaleZhCN:
		return LocaleZhCN
	case LocaleEn:
		return LocaleEn
	default:
		if trimmed := strings.TrimSpace(uiHint); trimmed != "" {
			lower := strings.ToLower(trimmed)
			if lower != "c" && lower != "posix" && !strings.HasPrefix(lower, "c.") {
				return NormalizeTag(trimmed)
			}
		}
		return DetectSystemLocale(os.Getenv)
	}
}

// T looks up key in the catalog for locale, falling back to English and finally
// to key itself. When args are provided, fmt.Sprintf formats the message.
func T(locale Locale, key string, args ...any) string {
	resolved := locale
	if _, ok := catalogs[resolved]; !ok {
		resolved = ResolveLocale(locale, "")
	}
	tmpl, ok := catalogs[resolved][key]
	if !ok {
		tmpl, ok = catalogs[LocaleEn][key]
		if !ok {
			tmpl = key
		}
	}
	if len(args) == 0 {
		return tmpl
	}
	return fmt.Sprintf(tmpl, args...)
}
