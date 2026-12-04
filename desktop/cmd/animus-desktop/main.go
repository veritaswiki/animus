package main

import (
	"encoding/json"
	"flag"
	"fmt"
	"log"
	"log/slog"
	"os"

	"github.com/egoist/mygo"
	mygoupdater "github.com/egoist/mygo/plugins/updater"
	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/assets"
	animuschan "github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/uiapp"
	"github.com/veritaswiki/animus/desktop/internal/updater"
	"github.com/veritaswiki/animus/desktop/internal/widget"
)

const defaultVersion = "0.4.1"

var (
	version = defaultVersion
	channel = ""
	commit  = ""
)

func main() {
	printSpec := flag.Bool("print-spec", false, "print resolved dual-channel isolation spec as JSON and exit")
	flag.Parse()

	spec, err := animuschan.ResolveFromEnv(channel)
	if err != nil {
		fmt.Fprintf(os.Stderr, "animus-desktop: %v\n", err)
		os.Exit(1)
	}

	appVersion := version
	if mygoVer := mygo.App.Version(); mygoVer != "" && appVersion == defaultVersion {
		appVersion = mygoVer
	}

	if *printSpec {
		out := struct {
			App     string          `json:"app"`
			Version string          `json:"version"`
			Commit  string          `json:"commit,omitempty"`
			Spec    animuschan.Spec `json:"spec"`
		}{
			App:     spec.DisplayName,
			Version: appVersion,
			Commit:  commit,
			Spec:    spec,
		}
		enc := json.NewEncoder(os.Stdout)
		enc.SetIndent("", "  ")
		if err := enc.Encode(out); err != nil {
			fmt.Fprintf(os.Stderr, "animus-desktop: encode error: %v\n", err)
			os.Exit(1)
		}
		return
	}

	// Register channel-locked pure-native GPU updater plugin (zero WebView dependency).
	mygo.Use(updater.NewNativePlugin(spec, assets.IconForChannel(spec.Channel.IsDev())))

	// Initialize Daemon client + Tier 2 Untrusted widget:// host BEFORE creating windows.
	daemonClient := daemon.NewClient(spec)
	widgetHost := widget.NewHost()
	if err := widgetHost.RegisterProtocol(); err != nil {
		log.Fatalf("animus-desktop: register widget:// protocol: %v", err)
	}

	studio := uiapp.NewStudio(spec, appVersion, commit, daemonClient, widgetHost)

	mygo.App.WhenReady(func() {
		mygo.Theme.SetSource(mygo.ThemeSystem)

		mygo.App.SetMenu(mygo.NewMenu([]*mygo.MenuItem{
			{
				Label: spec.DisplayName,
				Submenu: []*mygo.MenuItem{
					{Role: mygo.RoleAbout},
					mygoupdater.MenuItem(),
					mygo.Separator(),
					{Role: mygo.RoleQuit},
				},
			},
			{Role: mygo.RoleEditMenu},
			{Role: mygo.RoleWindowMenu},
		}))

		win := mygo.NewWindow(mygo.WindowOptions{
			Title:         spec.DisplayName,
			Width:         1360,
			Height:        860,
			MinWidth:      880,
			MinHeight:     560,
			StateKey:      "main-" + string(spec.Channel),
			TitleBarStyle: mygo.TitleBarHiddenInset,
			Content:       ui.View(studio.View),
		})
		win.OnClosed(func() {
			studio.Close()
		})

		studio.AttachWindow(win)
		studio.StartBackgroundConnect()

		// Record N-1 crash recovery state once the native GPU window is ready.
		if _, err := updater.RecordLastGood(spec, appVersion, commit); err != nil {
			slog.Warn("record last_good.json failed", "path", spec.LastGoodPath, "err", err)
		}
	})

	if err := mygo.App.Run(); err != nil {
		log.Fatalf("animus-desktop: %v", err)
	}
}
