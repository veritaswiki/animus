package main

import (
	"encoding/json"
	"fmt"
	"os"

	animuschan "github.com/veritaswiki/animus/desktop/internal/channel"
)

var (
	version = "0.1.0-dev"
	channel = ""
)

func main() {
	var (
		ch  animuschan.Channel
		err error
	)
	if channel != "" {
		ch, err = animuschan.Parse(channel)
	} else {
		ch, err = animuschan.FromEnv()
	}
	if err != nil {
		fmt.Fprintf(os.Stderr, "animus-desktop: %v\n", err)
		os.Exit(1)
	}

	home, err := os.UserHomeDir()
	if err != nil {
		fmt.Fprintf(os.Stderr, "animus-desktop: failed to resolve home dir: %v\n", err)
		os.Exit(1)
	}

	spec, err := animuschan.DeriveSpec(ch, home)
	if err != nil {
		fmt.Fprintf(os.Stderr, "animus-desktop: %v\n", err)
		os.Exit(1)
	}

	// Stage 2 will boot the MyGo v0.9.1 native GPU UI (`package ui` + embedded `ui.WebView`).
	out := struct {
		App     string          `json:"app"`
		Version string          `json:"version"`
		Spec    animuschan.Spec `json:"spec"`
	}{
		App:     "animus-desktop",
		Version: version,
		Spec:    spec,
	}
	enc := json.NewEncoder(os.Stdout)
	enc.SetIndent("", "  ")
	if err := enc.Encode(out); err != nil {
		fmt.Fprintf(os.Stderr, "animus-desktop: encode error: %v\n", err)
		os.Exit(1)
	}
}
