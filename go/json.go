package ferrisluanti

// The shapes the library's JSON has that Go has no type of its own for.

import (
	"encoding/json"
	"fmt"
	"strconv"
	"strings"
	"time"
)

// Pair is two values, a list of two in JSON.
type Pair[A, B any] struct {
	First  A
	Second B
}

// MarshalJSON writes the list.
func (p Pair[A, B]) MarshalJSON() ([]byte, error) {
	return json.Marshal([2]any{p.First, p.Second})
}

// UnmarshalJSON reads the list.
func (p *Pair[A, B]) UnmarshalJSON(text []byte) error {
	var both []json.RawMessage
	if err := json.Unmarshal(text, &both); err != nil {
		return err
	}
	if len(both) != 2 {
		return fmt.Errorf("ferrisluanti: not a pair: %s", text)
	}
	if err := json.Unmarshal(both[0], &p.First); err != nil {
		return err
	}
	return json.Unmarshal(both[1], &p.Second)
}

// Bytes is binary data, a list of numbers in JSON (Go's []byte would be
// base64).
type Bytes []byte

// MarshalJSON writes the numbers.
func (b Bytes) MarshalJSON() ([]byte, error) {
	if b == nil {
		return []byte("null"), nil
	}
	numbers := make([]uint16, len(b))
	for i, v := range b {
		numbers[i] = uint16(v)
	}
	return json.Marshal(numbers)
}

// UnmarshalJSON reads the numbers.
func (b *Bytes) UnmarshalJSON(text []byte) error {
	var numbers []uint16
	if err := json.Unmarshal(text, &numbers); err != nil {
		return err
	}
	if numbers == nil {
		*b = nil
		return nil
	}
	*b = make(Bytes, len(numbers))
	for i, v := range numbers {
		if v > 255 {
			return fmt.Errorf("ferrisluanti: not a byte: %d", v)
		}
		(*b)[i] = byte(v)
	}
	return nil
}

// Seconds is a time the library gives in seconds.
type Seconds float64

// Duration is the same time as Go has it.
func (s Seconds) Duration() time.Duration {
	return time.Duration(float64(s) * float64(time.Second))
}

// SecondsOf is a Go duration as the library takes it.
func SecondsOf(d time.Duration) Seconds { return Seconds(d.Seconds()) }

// unmarshalNamed reads a name, or a name with one value, into a string such as
// "Ready" or "Authenticating(Srp)".
func unmarshalNamed(text []byte) (string, error) {
	var name string
	if json.Unmarshal(text, &name) == nil {
		return name, nil
	}
	var with map[string]json.RawMessage
	if err := json.Unmarshal(text, &with); err != nil || len(with) != 1 {
		return "", fmt.Errorf("ferrisluanti: not a name: %s", text)
	}
	for kind, value := range with {
		var word string
		if json.Unmarshal(value, &word) != nil {
			word = string(value)
		}
		name = kind + "(" + word + ")"
	}
	return name, nil
}

// marshalNamed writes what unmarshalNamed read.
func marshalNamed(named string) ([]byte, error) {
	name, value, with := strings.Cut(strings.TrimSuffix(named, ")"), "(")
	if !with {
		return json.Marshal(named)
	}
	if number, err := strconv.ParseUint(value, 10, 64); err == nil {
		return json.Marshal(map[string]uint64{name: number})
	}
	return json.Marshal(map[string]string{name: value})
}
