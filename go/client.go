// Package ferrisluanti is a client for the Luanti protocol, to write bots in
// Go.
//
// The protocol itself is the Rust library ferris-luanti. A [Client] runs it as
// a helper program, ferris-luanti-ipc, one for each bot.
package ferrisluanti

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"sync"
	"time"
)

// Options say where to join, as whom, and which helper program to run.
type Options struct {
	// Helper is the path of the ferris-luanti-ipc program. Empty looks for it
	// on the PATH.
	Helper string
	// Server is the server's "host:port".
	Server string
	// Name is the player's name.
	Name string
	// Password is the account's password; the account is registered if the
	// name is free.
	Password string
	// Stderr is where the helper's complaints go; nil is os.Stderr.
	Stderr io.Writer
}

type loginMessage struct {
	Server   string         `json:"server"`
	Password string         `json:"password"`
	Config   map[string]any `json:"config"`
}

// Client is one bot on a server. Its methods may be used from several
// goroutines at once.
type Client struct {
	helper *helper
	// asker does requests: the helper, or in a test something else.
	asker asker

	mu     sync.Mutex
	closed bool
}

type asker interface {
	request(ctx context.Context, request any) (json.RawMessage, error)
}

// Login starts a helper and joins the server, returning once the join is
// complete. Canceling ctx gives it up.
func Login(ctx context.Context, options Options) (*Client, error) {
	stderr := options.Stderr
	if stderr == nil {
		stderr = os.Stderr
	}
	helper, err := startHelper(ctx, options.Helper, stderr)
	if err != nil {
		return nil, err
	}
	login := loginMessage{
		Server:   options.Server,
		Password: options.Password,
		Config:   map[string]any{"player_name": options.Name},
	}
	_, err = helper.ask(ctx, func(id uint64) any {
		return map[string]any{"login": map[string]any{"id": id, "login": login}}
	})
	if err != nil {
		helper.kill()
		return nil, fmt.Errorf("ferrisluanti: login: %w", err)
	}
	if err := helper.more(window); err != nil {
		helper.kill()
		return nil, fmt.Errorf("ferrisluanti: login: %w", err)
	}
	return &Client{helper: helper, asker: helper}, nil
}

// Request sends any request, as the library's JSON names it, and gives its
// answer: "Players", or map[string]any{"SendChat": ...}.
//
// If ctx is done first, a walk or a command waiting for its answer is
// canceled; anything else is carried out all the same.
func (c *Client) Request(ctx context.Context, request any) (json.RawMessage, error) {
	if c.isClosed() {
		return nil, ErrClosed
	}
	return c.asker.request(ctx, request)
}

func (c *Client) isClosed() bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.closed
}

// How long leaving may take before the helper is stopped.
const leaveLimit = 30 * time.Second

// Close leaves the server and ends the helper. It says how many chat messages
// and commands were still waiting to be sent, and so never were. Closing again
// does nothing.
func (c *Client) Close() (int, error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.closed {
		return 0, nil
	}
	c.closed = true
	ctx, cancel := context.WithTimeout(context.Background(), leaveLimit)
	defer cancel()
	var left departure
	answer, err := c.helper.request(ctx, "Disconnect")
	if err == nil {
		err = json.Unmarshal(answer, &left)
	}
	c.helper.end(ctx)
	return left.UnsentChat, err
}
