package ferrisluanti

// The types against testdata/samples.json, which a test in the Rust crate
// ferris-luanti-bindings keeps up to date with what the helper really sends.

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"reflect"
	"strconv"
	"testing"
)

// What each sample is read into.
var sampled = map[string]func() any{
	"AcceptViewers":       func() any { return new(ViewerAccess) },
	"Answers":             func() any { return new([]Submission) },
	"Block":               func() any { return new(MapBlock) },
	"CommandInfo":         func() any { return new(CommandInfo) },
	"CommandReply":        func() any { return new(CommandReply) },
	"Departure":           func() any { return new(departure) },
	"DetachedInventories": func() any { return new([]string) },
	"DigParams":           func() any { return new(DigParams) },
	"DistanceToNode":      func() any { return new(float32) },
	"DroppedItems":        func() any { return new([]DroppedItem) },
	"FindRememberedItems": func() any { return new([]RememberedItem) },
	"HazardAt":            func() any { return new(Hazard) },
	"InReach":             func() any { return new(bool) },
	"Inventory":           func() any { return new(Inventory) },
	"ItemDefinition":      func() any { return new(ItemDefinition) },
	"LoadedBlocks":        func() any { return new([]Pos) },
	"Media":               func() any { return new(Media) },
	"MediaNames":          func() any { return new([]string) },
	"Node":                func() any { return new(NamedNode) },
	"NodeDefinition":      func() any { return new(NodeDefinition) },
	"NodeMetadata":        func() any { return new(NodeMetadata) },
	"NodeNames":           func() any { return new([]NodeName) },
	"Object":              func() any { return new(Object) },
	"ObjectPosition":      func() any { return new(Vec3) },
	"Objects":             func() any { return new([]Object) },
	"OpenForm":            func() any { return new(Form) },
	"Player":              func() any { return new(Player) },
	"Players":             func() any { return new([]string) },
	"Pointed":             func() any { return new(Pointed) },
	"RememberedBlock":     func() any { return new(RememberedBlock) },
	"RememberedBlocks":    func() any { return new([]RememberedBlockSeen) },
	"RememberedInventory": func() any { return new(RememberedInventory) },
	"RememberedNode":      func() any { return new(RememberedNode) },
	"State":               func() any { return new(State) },
	"Status":              func() any { return new(Status) },
}

func samples(t *testing.T) map[string][]json.RawMessage {
	text, err := os.ReadFile("testdata/samples.json")
	if err != nil {
		t.Fatal(err)
	}
	var all map[string][]json.RawMessage
	if err := json.Unmarshal(text, &all); err != nil {
		t.Fatal(err)
	}
	return all
}

func generic(t *testing.T, text []byte) any {
	d := json.NewDecoder(bytes.NewReader(text))
	d.UseNumber()
	var value any
	if err := d.Decode(&value); err != nil {
		t.Fatalf("%v in %s", err, text)
	}
	return value
}

// differs says where two JSON values part, numbers being as near as the 32-bit
// floats they started as.
func differs(path string, want, got any) string {
	switch want := want.(type) {
	case map[string]any:
		got, ok := got.(map[string]any)
		if !ok {
			return fmt.Sprintf("%s: %v became %v", path, want, got)
		}
		for key := range got {
			if _, ok := want[key]; !ok {
				return fmt.Sprintf("%s.%s: is not in the sample", path, key)
			}
		}
		for key, value := range want {
			other, ok := got[key]
			if !ok {
				return fmt.Sprintf("%s.%s: was lost", path, key)
			}
			if d := differs(path+"."+key, value, other); d != "" {
				return d
			}
		}
	case []any:
		got, ok := got.([]any)
		if !ok || len(got) != len(want) {
			return fmt.Sprintf("%s: %v became %v", path, want, got)
		}
		for i := range want {
			if d := differs(fmt.Sprintf("%s[%d]", path, i), want[i], got[i]); d != "" {
				return d
			}
		}
	case json.Number:
		got, ok := got.(json.Number)
		if ok && got == want {
			return ""
		}
		a, errA := strconv.ParseFloat(string(want), 32)
		b, errB := strconv.ParseFloat(string(got), 32)
		if !ok || errA != nil || errB != nil || float32(a) != float32(b) {
			return fmt.Sprintf("%s: %v became %v", path, want, got)
		}
	default:
		if !reflect.DeepEqual(want, got) {
			return fmt.Sprintf("%s: %v became %v", path, want, got)
		}
	}
	return ""
}

func comesBack(t *testing.T, name string, sample []byte, into any) {
	t.Helper()
	d := json.NewDecoder(bytes.NewReader(sample))
	d.DisallowUnknownFields()
	if err := d.Decode(into); err != nil {
		t.Errorf("%s: %v", name, err)
		return
	}
	written, err := json.Marshal(into)
	if err != nil {
		t.Errorf("%s: %v", name, err)
		return
	}
	if d := differs(name, generic(t, sample), generic(t, written)); d != "" {
		t.Error(d)
	}
}

func TestEveryAnswerHasATypeThatHoldsAllOfIt(t *testing.T) {
	all := samples(t)
	for name, values := range all {
		if name == "Event" {
			continue
		}
		empty, ok := sampled[name]
		if !ok {
			t.Errorf("no type for %s", name)
			continue
		}
		for _, value := range values {
			comesBack(t, name, value, empty())
		}
	}
	for name := range sampled {
		if len(all[name]) == 0 {
			t.Errorf("no sample of %s", name)
		}
	}
}

func TestEveryEventHasATypeThatHoldsAllOfIt(t *testing.T) {
	events := samples(t)["Event"]
	if len(events) < 30 {
		t.Fatalf("only %d", len(events))
	}
	for _, sample := range events {
		event, err := parseEvent(sample)
		if err != nil {
			t.Error(err)
			continue
		}
		if unknown, ok := event.(UnknownEvent); ok {
			t.Errorf("no type for %s", unknown.Name)
			continue
		}
		var written []byte
		if message, ok := event.(Message); ok {
			written, err = json.Marshal(map[string]any{"Message": message.Raw})
		} else if reflect.TypeOf(event).NumField() == 0 {
			written, err = json.Marshal(event.Kind())
		} else {
			written, err = json.Marshal(map[string]any{event.Kind(): event})
		}
		if err != nil {
			t.Error(err)
			continue
		}
		if d := differs(event.Kind(), generic(t, sample), generic(t, written)); d != "" {
			t.Error(d)
		}
	}
}
