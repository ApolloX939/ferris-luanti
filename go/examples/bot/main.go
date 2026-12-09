// A bot that answers in chat.
//
//	go run ./examples/bot [server] [name]
//
// Say "!ping", "!pos" or "!come" to it; "!quit" sends it away. The password is
// read from FERRIS_LUANTI_PASSWORD (empty if not set), and the name is
// registered if it is free. The helper is looked for on the PATH, or where
// FERRIS_LUANTI_HELPER says.
package main

import (
	"context"
	"errors"
	"fmt"
	"log"
	"math"
	"os"
	"os/signal"
	"regexp"
	"time"

	ferris "github.com/ApolloX939/ferris-luanti/go"
)

// Servers often send chat as one line, "<name> text".
var said = regexp.MustCompile(`(?s)^<([^ <>]+)> (.*)$`)

func argument(n int, otherwise string) string {
	if len(os.Args) > n {
		return os.Args[n]
	}
	return otherwise
}

func main() {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt)
	defer stop()
	if err := run(ctx); err != nil && !errors.Is(err, context.Canceled) {
		log.Fatal(err)
	}
}

func run(ctx context.Context) error {
	name := argument(2, "GoBot")
	bot, err := ferris.Login(ctx, ferris.Options{
		Helper:   os.Getenv("FERRIS_LUANTI_HELPER"),
		Server:   argument(1, "127.0.0.1:30000"),
		Name:     name,
		Password: os.Getenv("FERRIS_LUANTI_PASSWORD"),
		Settings: ferris.Settings{
			// within what a server allows by default (8 messages in 10
			// seconds): the client's own default is higher, and the server
			// refuses what goes over
			Chat: &ferris.ChatLimits{Burst: new(float32(5)), PerSecond: new(float32(0.8))},
		},
	})
	if err != nil {
		return err
	}
	// leaves the server, however this ends
	defer bot.Close()

	if err := bot.SendChat(ctx, "hello: !ping !pos !come !quit"); err != nil {
		return err
	}
	for event, err := range bot.Events(ctx) {
		if err != nil {
			return err
		}
		chat, ok := event.(ferris.Chat)
		if !ok {
			continue
		}
		speaker, text := chat.Sender, chat.Message
		if parts := said.FindStringSubmatch(text); parts != nil {
			speaker, text = parts[1], parts[2]
		}
		if speaker == name {
			continue
		}
		switch text {
		case "!ping":
			err = bot.SendChat(ctx, "pong")
		case "!pos":
			err = tell(ctx, bot)
		case "!come":
			err = come(ctx, bot, speaker)
		case "!quit":
			return leave(ctx, bot)
		}
		if err != nil {
			return err
		}
	}
	return nil
}

func tell(ctx context.Context, bot *ferris.Client) error {
	player, err := bot.Player(ctx)
	if err != nil || player.Position == nil {
		return err
	}
	at := player.Position
	return bot.SendChat(ctx, fmt.Sprintf("I am at %.1f, %.1f, %.1f", at.X, at.Y, at.Z))
}

func come(ctx context.Context, bot *ferris.Client, speaker string) error {
	player, err := bot.PlayerObject(ctx, speaker)
	if err != nil {
		return err
	}
	if player == nil {
		return bot.SendChat(ctx, "I cannot see you")
	}
	node := func(v float32) int16 { return int16(math.Round(float64(v))) }
	at := ferris.Pos{X: node(player.Position.X), Y: node(player.Position.Y), Z: node(player.Position.Z)}
	err = bot.GoTo(ctx, at, ferris.PathOptions{}, time.Minute)
	// a way that cannot be found or walked is not the end of the bot
	var failure *ferris.Error
	if errors.As(err, &failure) {
		return bot.SendChat(ctx, "I cannot get there: "+failure.Message)
	}
	return err
}

// leave says goodbye. Chat is paced, and leaving drops what is still waiting.
func leave(ctx context.Context, bot *ferris.Client) error {
	if err := bot.SendChat(ctx, "bye"); err != nil {
		return err
	}
	for {
		status, err := bot.Status(ctx)
		if err != nil || status.QueuedChat == 0 {
			return err
		}
		time.Sleep(100 * time.Millisecond)
	}
}
