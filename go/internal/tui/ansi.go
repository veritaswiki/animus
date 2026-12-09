package tui

import (
	"fmt"
	"strings"
	"unicode/utf8"
)

const (
	ansiReset   = "\x1b[0m"
	ansiBold    = "\x1b[1m"
	ansiDim     = "\x1b[2m"
	ansiReverse = "\x1b[7m"
	ansiRed     = "\x1b[31m"
	ansiGreen   = "\x1b[32m"
	ansiYellow  = "\x1b[33m"
	ansiCyan    = "\x1b[36m"
	ansiWhite   = "\x1b[37m"
	ansiBrightB = "\x1b[94m"
)

func SanitizeTerminalText(s string) string {
	return SanitizeText(s)
}

func SanitizeText(s string) string {
	if s == "" {
		return ""
	}
	var b strings.Builder
	b.Grow(len(s))
	n := len(s)
	i := 0
	for i < n {
		c := s[i]
		if c == 0x1b {
			i = skipEscapeSeq(s, i)
			continue
		}
		if c == '\r' || c == '\n' || c == '\t' {
			b.WriteByte(' ')
			i++
			continue
		}
		if c < 0x20 || c == 0x7f {
			i++
			continue
		}
		if c < 0x80 {
			b.WriteByte(c)
			i++
			continue
		}
		r, size := utf8.DecodeRuneInString(s[i:])
		if r == utf8.RuneError && size == 1 {
			i++
			continue
		}
		if r == 0x9b {
			i = skipCSIBody(s, i+size)
			continue
		}
		if r == 0x9d || r == 0x90 || r == 0x98 || r == 0x9e || r == 0x9f {
			i = skipStringTerm(s, i+size)
			continue
		}
		if r >= 0x80 && r <= 0x9f {
			i += size
			continue
		}
		b.WriteString(s[i : i+size])
		i += size
	}
	return b.String()
}

func skipEscapeSeq(s string, start int) int {
	n := len(s)
	if start+1 >= n {
		return n
	}
	nxt := s[start+1]
	switch nxt {
	case '[':
		return skipCSIBody(s, start+2)
	case ']', 'P', 'X', '^', '_':
		return skipStringTerm(s, start+2)
	default:
		i := start + 1
		for i < n && s[i] >= 0x20 && s[i] <= 0x2f {
			i++
		}
		if i < n && s[i] >= 0x30 && s[i] <= 0x7e {
			return i + 1
		}
		return i
	}
}

func skipCSIBody(s string, i int) int {
	n := len(s)
	for i < n {
		c := s[i]
		if c >= 0x40 && c <= 0x7e {
			return i + 1
		}
		if c == 0x1b {
			return i
		}
		i++
	}
	return n
}

func skipStringTerm(s string, i int) int {
	n := len(s)
	for i < n {
		if s[i] == 0x07 {
			return i + 1
		}
		if s[i] == 0x1b && i+1 < n && s[i+1] == '\\' {
			return i + 2
		}
		r, size := utf8.DecodeRuneInString(s[i:])
		if r == 0x9c {
			return i + size
		}
		i += size
	}
	return n
}

func VisibleLen(s string) int {
	count := 0
	i := 0
	n := len(s)
	for i < n {
		if s[i] == 0x1b {
			i = skipEscapeSeq(s, i)
			continue
		}
		_, size := utf8.DecodeRuneInString(s[i:])
		count++
		i += size
	}
	return count
}

func ClipANSI(s string, maxCols int) string {
	if maxCols <= 0 {
		return ""
	}
	var b strings.Builder
	b.Grow(len(s))
	vis := 0
	sawANSI := false
	i := 0
	n := len(s)
	for i < n {
		if s[i] == 0x1b {
			end := skipEscapeSeq(s, i)
			b.WriteString(s[i:end])
			sawANSI = true
			i = end
			continue
		}
		if vis >= maxCols {
			break
		}
		_, size := utf8.DecodeRuneInString(s[i:])
		b.WriteString(s[i : i+size])
		vis++
		i += size
	}
	if sawANSI {
		b.WriteString(ansiReset)
	}
	return b.String()
}

func PadANSI(s string, width int) string {
	if width <= 0 {
		return ""
	}
	clipped := ClipANSI(s, width)
	vis := VisibleLen(clipped)
	if vis >= width {
		return clipped
	}
	return clipped + strings.Repeat(" ", width-vis)
}

type FrameDiffer struct {
	prev string
}

func (d *FrameDiffer) Reset() {
	d.prev = ""
}

func (d *FrameDiffer) RenderDiff(next string) string {
	diff := DiffFrame(d.prev, next)
	d.prev = next
	return diff
}

func DiffFrame(prev, next string) string {
	if prev == next {
		return ""
	}
	nextLines := strings.Split(next, "\n")
	var prevLines []string
	if prev != "" {
		prevLines = strings.Split(prev, "\n")
	}
	var b strings.Builder
	b.Grow(len(next) + 64)
	b.WriteString("\x1b[?25l")
	for i, line := range nextLines {
		if i < len(prevLines) && prevLines[i] == line {
			continue
		}
		b.WriteString(fmt.Sprintf("\x1b[%d;1H%s\x1b[K", i+1, line))
	}
	if len(prevLines) > len(nextLines) {
		for i := len(nextLines); i < len(prevLines); i++ {
			b.WriteString(fmt.Sprintf("\x1b[%d;1H\x1b[K", i+1))
		}
	}
	return b.String()
}
