// Package fanout defines bounded concurrent worker contracts (`RFC-COLONY-2027` Wave 2B).
package fanout

import "errors"

// ErrPoolClosed indicates a job was submitted after Shutdown.
var ErrPoolClosed = errors.New("fanout: pool closed")

// JobEnvelope represents a deterministic unit of work with an integer key and payload.
type JobEnvelope struct {
	ID      uint64
	Payload []byte
}
