package ferrisluanti

// What a login sends, kept in testdata/logins.json, which a test in the Rust
// crate ferris-luanti-bindings reads: it fails if one cannot be read as a
// login, or if a setting has no field here.

import (
	"encoding/json"
	"os"
	"strings"
	"testing"
	"time"
)

func logins() []Options {
	least := Options{Server: "host:30000", Name: "bot", Password: "secret"}

	most := least
	most.Settings = Settings{
		Language:            "de",
		Intent:              LoginOnly,
		JoinTimeout:         new(SecondsOf(90 * time.Second)),
		RemoteMedia:         new(false),
		Media:               new(OnlyMedia("a.png")),
		DeliverMedia:        new(true),
		ValidateDefinitions: new(true),
		Chat: &ChatLimits{
			Burst: new(float32(5)), PerSecond: new(float32(0.8)), MaxQueue: new(9),
		},
		TrackMap:        new(false),
		BlockMargin:     new(uint8(2)),
		ViewRange:       new(uint8(3)),
		FormspecVersion: new(uint16(6)),
	}
	most.Reconnect = &Reconnect{
		ServerRequest: true, TimedOut: true, Unexplained: true, Shutdown: true,
		Crash: true, Kicked: true, ServerFull: true, Attempts: new(uint32(7)),
		Delay: new(Seconds(2.5)), BanPhrases: []string{"banned"},
	}
	most.Memory = &MemorySettings{
		URL: "sqlite:memory.db", Name: "home", SaveChangesEvery: new(Seconds(1)),
	}
	most.MediaCache = "media"
	most.ForgottenBlockContents = true

	without := least
	without.Settings = Settings{
		NoJoinTimeout: true,
		KeepAllBlocks: true,
		Media:         new(NoMedia()),
		Chat:          &ChatLimits{UnlimitedQueue: true},
	}
	without.Reconnect = &Reconnect{}

	return []Options{least, most, without}
}

func TestEverySettingIsSent(t *testing.T) {
	var lines []string
	for _, options := range logins() {
		text, err := json.Marshal(options.login())
		if err != nil {
			t.Fatal(err)
		}
		lines = append(lines, string(text))
	}
	written := "[\n  " + strings.Join(lines, ",\n  ") + "\n]\n"
	const file = "testdata/logins.json"
	if os.Getenv("FERRIS_LUANTI_UPDATE_SAMPLES") != "" {
		if err := os.WriteFile(file, []byte(written), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	kept, err := os.ReadFile(file)
	if err != nil {
		t.Fatal(err)
	}
	if strings.ReplaceAll(string(kept), "\r\n", "\n") != written {
		t.Errorf("%s is out of date: run with FERRIS_LUANTI_UPDATE_SAMPLES=1, "+
			"then run the Rust tests", file)
	}
}

func TestWhatIsNotSetIsNotSent(t *testing.T) {
	text, err := json.Marshal(logins()[0].login())
	want := `{"server":"host:30000","password":"secret","config":{"player_name":"bot"}}`
	if err != nil || string(text) != want {
		t.Errorf("%s, %v", text, err)
	}
}

func TestNoLimitIsSentAsNull(t *testing.T) {
	text, err := json.Marshal(logins()[2].login())
	if err != nil {
		t.Fatal(err)
	}
	for _, null := range []string{`"join_timeout":null`, `"block_margin":null`, `"max_queue":null`} {
		if !strings.Contains(string(text), null) {
			t.Errorf("no %s in %s", null, text)
		}
	}
}
