package ferrisluanti

// What every method sends, kept in testdata/requests.json, which a test in the
// Rust crate ferris-luanti-bindings reads: it fails if one cannot be read as a
// request, or if a request has no method here. Set
// FERRIS_LUANTI_UPDATE_SAMPLES=1 to write the file anew.

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"reflect"
	"strings"
	"testing"
	"time"
)

// recorder keeps what is asked and answers with the sample of that request.
type recorder struct {
	answers map[string][]json.RawMessage
	asked   []json.RawMessage
}

// The sample that answers a request, where it is not named like it.
var answeredBy = map[string]string{
	"AnswerForm":     "Answers",
	"AnswerNodeForm": "Answers",
	"RunCommand":     "CommandReply",
	"Dig":            "DigParams",
	"PlayerObject":   "Object",
}

func (r *recorder) request(_ context.Context, request any) (json.RawMessage, error) {
	text, err := json.Marshal(request)
	if err != nil {
		return nil, err
	}
	r.asked = append(r.asked, text)
	var name string
	if json.Unmarshal(text, &name) != nil {
		var named map[string]json.RawMessage
		if err := json.Unmarshal(text, &named); err != nil {
			return nil, err
		}
		for key := range named {
			name = key
		}
	}
	switch name {
	case "InventoryFormspec", "FormspecPrepend":
		return json.RawMessage(`"size[8,9]"`), nil
	case "WieldItem", "Cancel":
		return json.RawMessage(`2`), nil
	case "ListCommands":
		return json.RawMessage(fmt.Sprintf("[%s]", r.answers["CommandInfo"][0])), nil
	case "FindPath":
		return r.answers["LoadedBlocks"][0], nil
	case "ItemNames":
		return r.answers["Players"][0], nil
	}
	if sample, ok := answeredBy[name]; ok {
		name = sample
	}
	if values := r.answers[name]; len(values) > 0 {
		return values[0], nil
	}
	return json.RawMessage("null"), nil
}

// call calls every method once.
func call(t *testing.T, c *Client) {
	ctx := testContext(t)
	pos, above := Pos{1, 2, 3}, Pos{1, 3, 3}
	vec := Vec3{1, 2, 3}
	region := Region{Min: Pos{-1, -1, -1}, Max: Pos{1, 1, 1}, SeenSince: 5}
	check := func(err error) {
		t.Helper()
		if err != nil {
			t.Error(err)
		}
	}
	// a result that was asked for and answered must be there
	got := func(value any, err error) {
		t.Helper()
		check(err)
		if err == nil && reflect.ValueOf(value).IsZero() {
			t.Errorf("nothing came back as %T", value)
		}
	}

	check(c.SendChat(ctx, "hi"))
	check(c.SendCommand(ctx, "status", ""))
	got(c.RunCommand(ctx, "status", "x", ReplyTiming{}))
	got(c.ListCommands(ctx, ReplyTiming{Quiet: new(Seconds(1)), Limit: new(Seconds(9))}))
	check(c.SetPosition(ctx, vec))
	check(c.Walk(ctx, WalkInput{}, 100*time.Millisecond))
	check(c.Walk(ctx, WalkInput{
		Heading: 90, Speed: 1, Jump: true, Sneak: true, Aux1: true, FastMove: true,
		FreeMove: true, Noclip: true, Autojump: true, Aux1Descends: true,
		AlwaysFlyFast: new(false), PitchMove: true, Pitch: 5,
	}, time.Second))
	got(c.FindPath(ctx, pos, PathOptions{}))
	got(c.FindPathRemembering(ctx, pos, PathOptions{
		MaxVisited: new(10), MaxDrop: new(uint8(1)), BodyHeight: new(uint8(2)),
		Diagonals: new(false), AvoidLiquid: new(false), AvoidHazards: new(false),
	}, region))
	check(c.WalkPath(ctx, []Pos{pos}, time.Minute))
	check(c.GoTo(ctx, pos, PathOptions{}, time.Minute))
	check(c.SetLook(ctx, 1, 2))
	check(c.LookAt(ctx, pos))
	check(c.SetViewRange(ctx, 4))
	check(c.SetHeldKeys(ctx, Keys{Sneak: true}))
	check(c.SetWieldIndex(ctx, 1))
	got(c.WieldItem(ctx, "default:dirt"))
	check(c.Interact(ctx, ActionUse, PointedNothing()))
	check(c.Interact(ctx, ActionPlace, PointedNode(pos, above)))
	check(c.Interact(ctx, ActionStartDigging, PointedObject(7)))
	got(c.Dig(ctx, pos))
	check(c.StartDigging(ctx, pos, above))
	check(c.FinishDigging(ctx, pos, above))
	check(c.StopDigging(ctx))
	check(c.Place(ctx, pos, above))
	check(c.PlaceSneaking(ctx, pos, above))
	check(c.PunchNode(ctx, pos))
	check(c.RightClick(ctx, pos))
	check(c.Punch(ctx, 7))
	check(c.InteractObject(ctx, 7))
	check(c.UseItem(ctx, PointedNothing()))
	check(c.UseItemSneaking(ctx, PointedNode(pos, above)))
	check(c.Activate(ctx))
	check(c.Respawn(ctx))
	for _, action := range []InventoryAction{
		Move{Count: 1, From: CurrentPlayer(), FromList: "main", To: NodeInventory(pos), ToList: "main"},
		MoveSomewhere{From: PlayerInventory("a"), FromList: "main", To: DetachedInventory("b"), ToList: "x"},
		Drop{Count: 1, From: CurrentPlayer(), FromList: "main"},
		CraftAction{Count: 1, CraftInv: CurrentPlayer()},
	} {
		check(c.InventoryAction(ctx, action))
	}
	check(c.MoveItems(ctx, 1, "main", 0, "craft", 1))
	check(c.DropItems(ctx, 1, "main", 0))
	check(c.Craft(ctx, 1))
	got(c.OpenForm(ctx, "size[1,1]"))
	got(c.AnswerForm(ctx, "f", "size[1,1]",
		SetText{Name: "a", Text: "b"}, SetChecked{Name: "a", Checked: true},
		SelectItem{Name: "a", Index: 1}, SelectTab{Name: "a", Index: 1},
		SetScroll{Name: "a", Value: -1}, SetKey{Name: "a", Key: "KEY_KEY_A"},
		ClickAction{Name: "a", Action: "b"}, SelectRow{Name: "a", Row: 1, DoubleClick: true},
		Press{Button: "ok"}, Enter{Field: "a"}, KeyEnter{}, KeyUp{}, KeyDown{},
		CloseForm{}, SubmitForm{}))
	got(c.AnswerNodeForm(ctx, pos, "", Press{Button: "ok"}))
	check(c.SendFormFields(ctx, "f", map[string]string{"a": "b"}))
	check(c.SendNodeFields(ctx, pos, "", nil))
	got(c.InventoryFormspec(ctx))
	got(c.FormspecPrepend(ctx))
	got(c.Node(ctx, pos))
	got(c.NodeMetadata(ctx, pos))
	got(c.LoadedBlocks(ctx))
	got(c.Block(ctx, pos))
	got(c.NodeNames(ctx))
	got(c.ItemNames(ctx))
	got(c.NodeDefinition(ctx, "a:b"))
	got(c.ItemDefinition(ctx, "a:b"))
	got(c.HazardAt(ctx, pos))
	got(c.DistanceToNode(ctx, pos))
	got(c.InReach(ctx, pos))
	got(c.DigParams(ctx, pos))
	got(c.Objects(ctx))
	got(c.Object(ctx, 1))
	got(c.ObjectPosition(ctx, 1))
	got(c.PlayerObject(ctx, "other"))
	got(c.Players(ctx))
	got(c.DroppedItems(ctx, vec, 2))
	got(c.Inventory(ctx, CurrentPlayer()))
	got(c.DetachedInventories(ctx))
	got(c.Player(ctx))
	got(c.Status(ctx))
	got(c.State(ctx))
	check(c.FlushMemory(ctx))
	got(c.RememberedNode(ctx, pos))
	got(c.RememberedBlock(ctx, pos))
	got(c.RememberedBlocks(ctx, region))
	got(c.RememberedInventory(ctx, pos))
	got(c.FindRememberedItems(ctx, "a:b"))
	got(c.MediaNames(ctx))
	got(c.Media(ctx, "a.png"))
	check(c.Screenshot(ctx, "view.png", ScreenshotOptions{}))
	check(c.Screenshot(ctx, "view.png", ScreenshotOptions{
		ThirdPerson: true, FullBright: true, HideHUD: true, Width: 64, Height: 48,
	}))
	got(c.AcceptViewers(ctx, ViewerOptions{}))
	got(c.AcceptViewers(ctx, ViewerOptions{Address: "127.0.0.1:30500", Token: "t"}))
	check(c.Activity(ctx, "mining"))
	check(c.AllowControl(ctx, true))
	got(c.Pointed(ctx))
	got(c.PointedToward(ctx, 10, 20))
	got(c.CancelAll(ctx))
}

func TestEveryMethodSendsItsRequest(t *testing.T) {
	r := &recorder{answers: samples(t)}
	call(t, &Client{asker: r})

	var lines []string
	for _, request := range r.asked {
		lines = append(lines, string(request))
	}
	// what Close sends
	lines = append(lines, `"Disconnect"`)
	written := "[\n  " + strings.Join(lines, ",\n  ") + "\n]\n"
	const file = "testdata/requests.json"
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

func TestNothingThereIsNil(t *testing.T) {
	c := &Client{asker: &recorder{}}
	node, err := c.Node(testContext(t), Pos{})
	if err != nil || node != nil {
		t.Errorf("%v, %v", node, err)
	}
}
