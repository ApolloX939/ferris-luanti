package ferrisluanti

// How to join: the options of [Login] and how they are sent.

import (
	"encoding/json"
	"io"
)

// Options say where to join, as whom, and how. Only Server, Name and Password
// are needed; what is left unset is the library's default.
type Options struct {
	// Helper is the path of the ferris-luanti-ipc program. Empty looks for it
	// on the PATH.
	Helper string
	// Server is the server's "host:port".
	Server string
	// Name is the player's name.
	Name string
	// Password is the account's password; the account is registered if the
	// name is free (see [Settings.Intent]).
	Password string
	// Settings are the session's.
	Settings Settings
	// Reconnect says whether and how to come back when the connection is
	// lost; nil does not.
	Reconnect *Reconnect
	// Memory keeps what the bot sees in a database; nil keeps nothing.
	Memory *MemorySettings
	// MediaCache is a folder to keep the server's media files in, so that
	// they are only downloaded once. Several bots may share one.
	MediaCache string
	// ForgottenBlockContents makes the [BlocksForgotten] event carry the
	// blocks, not only their positions.
	ForgottenBlockContents bool
	// Stderr is where the helper's complaints go; nil is os.Stderr.
	Stderr io.Writer
}

// AuthIntent is whether to log in, to register, or whichever applies.
type AuthIntent string

// The intents.
const (
	LoginOrRegister AuthIntent = "LoginOrRegister"
	LoginOnly       AuthIntent = "LoginOnly"
	RegisterOnly    AuthIntent = "RegisterOnly"
)

// Settings are how a session behaves. A zero field is the default.
//
//	ferrisluanti.Settings{ViewRange: new(uint8(2))}
type Settings struct {
	// Language is the language to ask the server for; empty is none.
	Language string
	// Intent is [LoginOrRegister] unless set.
	Intent AuthIntent
	// JoinTimeout is how long a join may stall (30 s).
	JoinTimeout *Seconds
	// NoJoinTimeout waits for ever instead.
	NoJoinTimeout bool
	// RemoteMedia downloads media from the server's web server (true).
	RemoteMedia *bool
	// Media is which files to get ([AllMedia]).
	Media *MediaPolicy
	// DeliverMedia puts the files' contents in [MediaReceived] (false).
	DeliverMedia *bool
	// ValidateDefinitions reads every definition as it arrives (false).
	ValidateDefinitions *bool
	// Chat limits how fast chat is sent.
	Chat *ChatLimits
	// TrackMap keeps the map, and what is in it (true).
	TrackMap *bool
	// BlockMargin is how far beyond the view range, in map blocks, blocks are
	// kept (2).
	BlockMargin *uint8
	// KeepAllBlocks never forgets one instead.
	KeepAllBlocks bool
	// ViewRange is how far, in map blocks, the server sends the world (4).
	ViewRange *uint8
	// FormspecVersion is the newest formspec version to say is understood.
	FormspecVersion *uint16
}

// ChatLimits is how fast chat and commands are sent; the rest wait their turn.
// The server has a limit of its own, by default 8 messages in 10 seconds, and
// refuses what goes over it.
type ChatLimits struct {
	// Burst is how many may go at once (10).
	Burst *float32
	// PerSecond is how many a second after that (1.25).
	PerSecond *float32
	// MaxQueue is how many may wait (20).
	MaxQueue *int
	// UnlimitedQueue lets any number wait instead.
	UnlimitedQueue bool
}

// MediaPolicy is which media files to get.
type MediaPolicy struct {
	name string
	only []string
}

// AllMedia gets every file.
func AllMedia() MediaPolicy { return MediaPolicy{name: "All"} }

// NoMedia gets none.
func NoMedia() MediaPolicy { return MediaPolicy{name: "None"} }

// OnlyMedia gets the named files.
func OnlyMedia(names ...string) MediaPolicy { return MediaPolicy{only: names} }

// MarshalJSON writes it as the library names it.
func (p MediaPolicy) MarshalJSON() ([]byte, error) {
	if p.name != "" {
		return json.Marshal(p.name)
	}
	only := p.only
	if only == nil {
		only = []string{}
	}
	return json.Marshal(map[string][]string{"Only": only})
}

// Reconnect says after which endings to join again. The zero value never does.
type Reconnect struct {
	// ServerRequest is a server asking for it.
	ServerRequest bool `json:"server_request,omitzero"`
	// TimedOut is the server going quiet.
	TimedOut bool `json:"timed_out,omitzero"`
	// Unexplained is the connection closing with no reason given.
	Unexplained bool `json:"unexplained,omitzero"`
	Shutdown    bool `json:"shutdown,omitzero"`
	Crash       bool `json:"crash,omitzero"`
	Kicked      bool `json:"kicked,omitzero"`
	ServerFull  bool `json:"server_full,omitzero"`
	// Attempts is how often to try (3).
	Attempts *uint32 `json:"attempts,omitzero"`
	// Delay is the wait before each try (5 s).
	Delay *Seconds `json:"delay,omitzero"`
	// BanPhrases in a kick's reason mean not to come back.
	BanPhrases []string `json:"ban_phrases,omitzero"`
}

// MemorySettings is where long-term memory is kept.
type MemorySettings struct {
	// URL is "sqlite:PATH", for a file, or a "postgres://" URL.
	URL string `json:"url"`
	// Name is what to call the server: what is remembered is kept under it.
	Name string `json:"name"`
	// SaveChangesEvery is how long a changed block waits before it is saved
	// (15 s).
	SaveChangesEvery *Seconds `json:"save_changes_every,omitzero"`
}

// nullable is a setting that is left out, given, or given as null.
type nullable[T any] struct {
	set   bool
	value *T
}

// limit is null if there is to be none, and otherwise the value if one is set.
func limit[T any](value *T, none bool) nullable[T] {
	if none {
		return nullable[T]{set: true}
	}
	return nullable[T]{set: value != nil, value: value}
}

func (n nullable[T]) IsZero() bool { return !n.set }

func (n nullable[T]) MarshalJSON() ([]byte, error) { return json.Marshal(n.value) }

type loginMessage struct {
	Server                 string          `json:"server"`
	Password               string          `json:"password"`
	Config                 configMessage   `json:"config"`
	Reconnect              *Reconnect      `json:"reconnect,omitzero"`
	Memory                 *MemorySettings `json:"memory,omitzero"`
	MediaCache             string          `json:"media_cache,omitzero"`
	ForgottenBlockContents bool            `json:"forgotten_block_contents,omitzero"`
}

type configMessage struct {
	PlayerName          string            `json:"player_name"`
	Language            string            `json:"language,omitzero"`
	Intent              AuthIntent        `json:"intent,omitzero"`
	JoinTimeout         nullable[Seconds] `json:"join_timeout,omitzero"`
	RemoteMedia         *bool             `json:"remote_media,omitzero"`
	Media               *MediaPolicy      `json:"media,omitzero"`
	DeliverMedia        *bool             `json:"deliver_media,omitzero"`
	ValidateDefinitions *bool             `json:"validate_definitions,omitzero"`
	Chat                *chatMessage      `json:"chat,omitzero"`
	TrackMap            *bool             `json:"track_map,omitzero"`
	BlockMargin         nullable[uint8]   `json:"block_margin,omitzero"`
	ViewRange           *uint8            `json:"view_range,omitzero"`
	FormspecVersion     *uint16           `json:"formspec_version,omitzero"`
}

type chatMessage struct {
	Burst     *float32      `json:"burst,omitzero"`
	PerSecond *float32      `json:"per_second,omitzero"`
	MaxQueue  nullable[int] `json:"max_queue,omitzero"`
}

// login is the options as the helper takes them.
func (o Options) login() loginMessage {
	s := o.Settings
	config := configMessage{
		PlayerName:          o.Name,
		Language:            s.Language,
		Intent:              s.Intent,
		JoinTimeout:         limit(s.JoinTimeout, s.NoJoinTimeout),
		RemoteMedia:         s.RemoteMedia,
		Media:               s.Media,
		DeliverMedia:        s.DeliverMedia,
		ValidateDefinitions: s.ValidateDefinitions,
		TrackMap:            s.TrackMap,
		BlockMargin:         limit(s.BlockMargin, s.KeepAllBlocks),
		ViewRange:           s.ViewRange,
		FormspecVersion:     s.FormspecVersion,
	}
	if s.Chat != nil {
		config.Chat = &chatMessage{
			Burst:     s.Chat.Burst,
			PerSecond: s.Chat.PerSecond,
			MaxQueue:  limit(s.Chat.MaxQueue, s.Chat.UnlimitedQueue),
		}
	}
	return loginMessage{
		Server:                 o.Server,
		Password:               o.Password,
		Config:                 config,
		Reconnect:              o.Reconnect,
		Memory:                 o.Memory,
		MediaCache:             o.MediaCache,
		ForgottenBlockContents: o.ForgottenBlockContents,
	}
}
