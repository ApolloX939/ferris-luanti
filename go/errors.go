package ferrisluanti

import (
	"encoding/json"
	"errors"
)

var (
	// ErrClosed means the client has left, or its helper has gone.
	ErrClosed = errors.New("the client has left")
	// ErrCanceled means the request was given up, or another replaced it.
	ErrCanceled = errors.New("the request was canceled")
)

// Error is why a request, or the connection, failed.
type Error struct {
	// Message is for people.
	Message string `json:"message"`
	// Detail is the library's error, to match on.
	Detail json.RawMessage `json:"error"`
}

func (e *Error) Error() string { return e.Message }

// Is tells [ErrClosed] and [ErrCanceled] apart from other failures.
func (e *Error) Is(target error) bool {
	var name string
	if json.Unmarshal(e.Detail, &name) != nil {
		return false
	}
	return name == "Closed" && target == ErrClosed ||
		name == "Canceled" && target == ErrCanceled
}

// DeniedError is a server refusing the player, at login or later.
type DeniedError struct {
	// Reason is the server's reason, such as "WrongPassword".
	Reason string
	// CustomReason is what the server added in words, if anything.
	CustomReason string

	failure *Error
}

func (e *DeniedError) Error() string { return e.failure.Message }

// Unwrap gives the [Error] this is.
func (e *DeniedError) Unwrap() error { return e.failure }

// asError gives the most telling error for a failure.
func asError(failure *Error) error {
	var detail struct {
		Client struct {
			Denied *struct {
				Reason       json.RawMessage `json:"reason"`
				CustomReason string          `json:"custom_reason"`
			}
		}
	}
	// other shapes are not a refusal
	if json.Unmarshal(failure.Detail, &detail) != nil || detail.Client.Denied == nil {
		return failure
	}
	denied := detail.Client.Denied
	var reason string
	if json.Unmarshal(denied.Reason, &reason) != nil {
		// a reason that carries something, kept as it is
		reason = string(denied.Reason)
	}
	return &DeniedError{Reason: reason, CustomReason: denied.CustomReason, failure: failure}
}
