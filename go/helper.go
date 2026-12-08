package ferrisluanti

// The helper program and the lines to and from it.

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os/exec"
	"sync"
)

const (
	helperName = "ferris-luanti-ipc"
	// The version of the messages this package speaks.
	protocol = 1
	// How many events the helper may be ahead of the program. The rest wait in
	// the helper, which drops the oldest if they pile up.
	window = 64
)

type reply struct {
	ID    uint64          `json:"id"`
	OK    json.RawMessage `json:"ok"`
	Error *Error          `json:"error"`
}

type line struct {
	Hello *struct {
		Version  string `json:"version"`
		Protocol int    `json:"protocol"`
	} `json:"hello"`
	Answer *reply          `json:"answer"`
	Event  json.RawMessage `json:"event"`
	// Ended is "null" for an ordinary end, and absent otherwise.
	Ended json.RawMessage `json:"ended"`
}

type helper struct {
	process *exec.Cmd
	input   io.WriteCloser
	output  *bufio.Reader

	writing sync.Mutex

	mu      sync.Mutex
	last    uint64
	waiting map[uint64]chan reply
	// done is closed once the helper says no more.
	done chan struct{}

	// events is closed after the last one; why then says how it ended.
	events chan json.RawMessage
	why    error
	// taken counts the events read since more were last asked for.
	taken int
}

func startHelper(ctx context.Context, path string, stderr io.Writer) (*helper, error) {
	if path == "" {
		found, err := exec.LookPath(helperName)
		if err != nil {
			return nil, fmt.Errorf("ferrisluanti: no %s on the PATH: get it from the "+
				"project's GitHub releases, or set Options.Helper: %w", helperName, err)
		}
		path = found
	}
	process := exec.Command(path)
	process.Stderr = stderr
	input, err := process.StdinPipe()
	if err != nil {
		return nil, fmt.Errorf("ferrisluanti: %w", err)
	}
	output, err := process.StdoutPipe()
	if err != nil {
		return nil, fmt.Errorf("ferrisluanti: %w", err)
	}
	if err := process.Start(); err != nil {
		return nil, fmt.Errorf("ferrisluanti: cannot start %s: %w", path, err)
	}
	h := &helper{
		process: process,
		input:   input,
		output:  bufio.NewReader(output),
		waiting: map[uint64]chan reply{},
		done:    make(chan struct{}),
		events:  make(chan json.RawMessage, window),
	}
	// a program that is not the helper may never greet
	stop := context.AfterFunc(ctx, func() { process.Process.Kill() })
	err = h.greet()
	if !stop() {
		err = ctx.Err()
	}
	if err != nil {
		process.Process.Kill()
		process.Wait()
		return nil, fmt.Errorf("ferrisluanti: %s: %w", path, err)
	}
	go h.listen()
	return h, nil
}

func (h *helper) read() (line, error) {
	var said line
	text, err := h.output.ReadBytes('\n')
	if err != nil {
		return said, err
	}
	err = json.Unmarshal(text, &said)
	return said, err
}

func (h *helper) greet() error {
	said, err := h.read()
	if err != nil || said.Hello == nil {
		return fmt.Errorf("not the helper (no greeting): %v", err)
	}
	if said.Hello.Protocol != protocol {
		return fmt.Errorf("version %s speaks protocol %d, and this package %d: "+
			"use the helper from the same release as the package",
			said.Hello.Version, said.Hello.Protocol, protocol)
	}
	return nil
}

// listen hands out what the helper says until it says no more.
func (h *helper) listen() {
	ended := false
	end := func(why error) {
		if !ended {
			ended = true
			h.why = why
			close(h.events)
		}
	}
	for {
		said, err := h.read()
		if err != nil {
			break
		}
		switch {
		case said.Event != nil && !ended:
			// there is room: no more come than were asked for
			h.events <- said.Event
		case said.Ended != nil:
			end(endedBecause(said.Ended))
		case said.Answer != nil:
			h.mu.Lock()
			waiting := h.waiting[said.Answer.ID]
			delete(h.waiting, said.Answer.ID)
			h.mu.Unlock()
			if waiting != nil {
				waiting <- *said.Answer
			}
		}
	}
	end(fmt.Errorf("%w: its helper has gone", ErrClosed))
	close(h.done)
}

// endedBecause is [ErrClosed] itself for an ordinary end.
func endedBecause(cause json.RawMessage) error {
	var failure *Error
	if err := json.Unmarshal(cause, &failure); err != nil || failure == nil {
		return ErrClosed
	}
	return fmt.Errorf("%w: %w", ErrClosed, asError(failure))
}

// more asks for this many more events.
func (h *helper) more(count int) error {
	return h.write(map[string]any{"events": map[string]any{"count": count}})
}

// took notes that an event was read, and asks for more now and then.
func (h *helper) took() {
	h.mu.Lock()
	h.taken++
	count := h.taken
	if count >= window/2 {
		h.taken = 0
	}
	h.mu.Unlock()
	if count >= window/2 {
		// a helper that has gone is heard of through its events
		h.more(count)
	}
}

func (h *helper) write(message any) error {
	text, err := json.Marshal(message)
	if err != nil {
		return fmt.Errorf("ferrisluanti: %w", err)
	}
	h.writing.Lock()
	defer h.writing.Unlock()
	if _, err := h.input.Write(append(text, '\n')); err != nil {
		return fmt.Errorf("%w: %v", ErrClosed, err)
	}
	return nil
}

// ask sends the message made for a new id and waits for its answer.
func (h *helper) ask(ctx context.Context, message func(id uint64) any) (json.RawMessage, error) {
	answer := make(chan reply, 1)
	h.mu.Lock()
	h.last++
	id := h.last
	h.waiting[id] = answer
	h.mu.Unlock()
	defer func() {
		h.mu.Lock()
		delete(h.waiting, id)
		h.mu.Unlock()
	}()

	if err := h.write(message(id)); err != nil {
		return nil, err
	}
	select {
	case said := <-answer:
		return said.result()
	case <-h.done:
		// it may have answered just before going
		select {
		case said := <-answer:
			return said.result()
		default:
			return nil, fmt.Errorf("%w: its helper has gone", ErrClosed)
		}
	case <-ctx.Done():
		// only walks and commands can stop halfway; the answer is not wanted
		h.write(map[string]any{"cancel": map[string]any{"id": id}})
		return nil, ctx.Err()
	}
}

func (r reply) result() (json.RawMessage, error) {
	if r.Error != nil {
		return nil, asError(r.Error)
	}
	return r.OK, nil
}

func (h *helper) request(ctx context.Context, request any) (json.RawMessage, error) {
	return h.ask(ctx, func(id uint64) any {
		return map[string]any{"request": map[string]any{"id": id, "request": request}}
	})
}

// end closes the helper's input, which ends it.
func (h *helper) end(ctx context.Context) {
	h.input.Close()
	select {
	case <-h.done:
	case <-ctx.Done():
		h.process.Process.Kill()
		<-h.done
	}
	h.process.Wait()
}

func (h *helper) kill() {
	h.process.Process.Kill()
	<-h.done
	h.process.Wait()
}
