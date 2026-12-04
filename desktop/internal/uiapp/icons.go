package uiapp

import "github.com/egoist/mygo/ui"

// Crisp monochrome geometric vector icons parsed once at package init.
// Zero Emoji used anywhere in the UI; all icons inherit theme text color cleanly.
var (
	iconGear = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="2.5"/><path d="M8 1.8v1.6M8 12.6v1.6M1.8 8h1.6M12.6 8h1.6M3.6 3.6l1.1 1.1M11.3 11.3l1.1 1.1M12.4 3.6l-1.1 1.1M4.7 11.3l-1.1 1.1"/></svg>`))

	iconCommand = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 5.5h5v5h-5z"/><path d="M5.5 5.5V4a1.5 1.5 0 1 0-1.5 1.5h1.5zM10.5 5.5V4A1.5 1.5 0 1 1 12 5.5h-1.5zM5.5 10.5V12A1.5 1.5 0 1 1 4 10.5h1.5zM10.5 10.5V12a1.5 1.5 0 1 0 1.5-1.5h-1.5z"/></svg>`))

	iconPlus = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M8 3v10M3 8h10"/></svg>`))

	iconSidebarRight = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="2.5" width="12" height="11" rx="2"/><path d="M10 2.5v11"/></svg>`))

	iconSearch = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><circle cx="7" cy="7" r="4.2"/><path d="M10.2 10.2L13.5 13.5"/></svg>`))

	iconChevronRight = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M6 3.8L10.2 8 6 12.2"/></svg>`))

	iconChevronDown = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M3.8 6L8 10.2 12.2 6"/></svg>`))

	iconSpark = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2l1.4 3.8L13.2 7.2 9.4 8.6 8 12.4 6.6 8.6 2.8 7.2 6.6 5.8z"/></svg>`))

	iconFile = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M4 2.2h5.2L12.5 5.5v8.3H4z"/><path d="M9.2 2.2v3.3h3.3"/></svg>`))

	iconEdit = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M3 13h2.4l7-7-2.4-2.4-7 7z"/><path d="M8.8 4.8l2.4 2.4"/></svg>`))

	iconTerminal = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="2.5" width="12" height="11" rx="2"/><path d="M5 6.2l2.2 1.8L5 9.8M8.5 9.8h2.5"/></svg>`))

	iconCheck = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M3.2 8.4l3.2 3.2 6.4-6.8"/></svg>`))

	iconNetwork = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="3.5" r="1.8"/><circle cx="3.5" cy="12" r="1.8"/><circle cx="12.5" cy="12" r="1.8"/><path d="M7 5L4.5 10.4M9 5l2.5 5.4M5.3 12h5.4"/></svg>`))

	iconArrowDown = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M8 3v9.5M4.2 8.8L8 12.6l3.8-3.8"/></svg>`))

	iconShield = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2.2l4.8 1.8v3.8c0 3.1-2 5.2-4.8 6-2.8-.8-4.8-2.9-4.8-6V4z"/></svg>`))

	iconSplit = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="2.5" width="12" height="11" rx="2"/><path d="M8 2.5v11"/></svg>`))

	iconClose = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M4 4l8 8M12 4l-8 8"/></svg>`))

	iconRefresh = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M13 8a5 5 0 1 1-1.4-3.5"/><path d="M13 2.5v2.8h-2.8"/></svg>`))

	iconFork = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><circle cx="4.5" cy="3.5" r="1.5"/><circle cx="11.5" cy="3.5" r="1.5"/><circle cx="8" cy="12.5" r="1.5"/><path d="M4.5 5v2c0 1.4 3.5 1.4 3.5 3v1M11.5 5v2c0 1.4-3.5 1.4-3.5 3"/></svg>`))

	iconTrash = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2.8 4.4h10.4M6 4.4V3a1 1 0 0 1 1-1h2a1 1 0 0 1 1 1v1.4M4.4 4.4l.7 8.4a1.2 1.2 0 0 0 1.2 1.1h3.4a1.2 1.2 0 0 0 1.2-1.1l.7-8.4"/></svg>`))

	iconStop = ui.MustParseSVG([]byte(`<svg viewBox="0 0 16 16" fill="currentColor"><rect x="4" y="4" width="8" height="8" rx="1.6"/></svg>`))
)

func renderIcon(c *ui.Context, svg *ui.SVG, size float32, color ui.Color) {
	if svg == nil {
		return
	}
	ui.Icon(c, svg).Size(size, size).TextColor(color).Shrink(0)
}

func toolCategoryIcon(category string) *ui.SVG {
	switch category {
	case "read":
		return iconFile
	case "edit":
		return iconEdit
	case "exec":
		return iconTerminal
	case "test":
		return iconCheck
	case "search":
		return iconSearch
	case "mesh":
		return iconNetwork
	default:
		return iconSpark
	}
}
