package ferrisluanti

// A method for everything a client can be asked. Positions are nodes unless
// they say otherwise. A result that is a pointer is nil where there is nothing,
// such as a node in a block that is not loaded.

import (
	"context"
	"encoding/json"
	"fmt"
	"time"
)

// fields of a request.
type with map[string]any

// do asks for something that has no answer to read.
func (c *Client) do(ctx context.Context, name string, fields with) error {
	var request any = name
	if fields != nil {
		request = with{name: fields}
	}
	_, err := c.Request(ctx, request)
	return err
}

// ask asks for something and reads the answer.
func ask[T any](ctx context.Context, c *Client, name string, fields with) (T, error) {
	var answer T
	var request any = name
	if fields != nil {
		request = with{name: fields}
	}
	raw, err := c.Request(ctx, request)
	if err != nil {
		return answer, err
	}
	if err := json.Unmarshal(raw, &answer); err != nil {
		return answer, fmt.Errorf("ferrisluanti: the answer to %s: %w", name, err)
	}
	return answer, nil
}

// seconds of a step, which the library keeps in 32 bits.
func seconds(d time.Duration) float32 { return float32(d.Seconds()) }

// Chat and commands.

// SendChat says something.
func (c *Client) SendChat(ctx context.Context, text string) error {
	return c.do(ctx, "SendChat", with{"text": text})
}

// SendCommand sends a chat command, without the "/", and does not wait for its
// answer.
func (c *Client) SendCommand(ctx context.Context, command, args string) error {
	return c.do(ctx, "SendCommand", with{"command": command, "args": args})
}

// RunCommand sends a chat command and collects its answer.
func (c *Client) RunCommand(ctx context.Context, command, args string, timing ReplyTiming) (CommandReply, error) {
	return ask[CommandReply](ctx, c, "RunCommand",
		with{"command": command, "args": args, "timing": timing})
}

// ListCommands gives every command the server's /help lists.
func (c *Client) ListCommands(ctx context.Context, timing ReplyTiming) ([]CommandInfo, error) {
	return ask[[]CommandInfo](ctx, c, "ListCommands", with{"timing": timing})
}

// Moving and looking.

// SetPosition puts the player somewhere, which the server may not accept. It
// ends any walk.
func (c *Client) SetPosition(ctx context.Context, position Vec3) error {
	return c.do(ctx, "SetPosition", with{"position": position})
}

// Walk moves for dt as a player's client would, with gravity and collision.
// Call it about every tenth of a second; with no speed the player stands, or
// falls.
func (c *Client) Walk(ctx context.Context, input WalkInput, dt time.Duration) error {
	return c.do(ctx, "Walk", with{"input": input, "dt": seconds(dt)})
}

// FindPath finds a way on foot to a node: the nodes to walk through.
func (c *Client) FindPath(ctx context.Context, to Pos, options PathOptions) ([]Pos, error) {
	return ask[[]Pos](ctx, c, "FindPath", with{"to": to, "options": options})
}

// FindPathRemembering is [Client.FindPath] going also by the blocks long-term
// memory holds in a region, where none is loaded.
func (c *Client) FindPathRemembering(ctx context.Context, to Pos, options PathOptions, memory Region) ([]Pos, error) {
	return ask[[]Pos](ctx, c, "FindPath", with{"to": to, "options": options, "memory": memory})
}

// WalkPath walks a path, taking at most limit. Canceling ctx stops the walk.
func (c *Client) WalkPath(ctx context.Context, path []Pos, limit time.Duration) error {
	return c.do(ctx, "WalkPath", with{"path": path, "limit": limit.Seconds()})
}

// GoTo finds a way to a node and walks it, taking at most limit. Canceling ctx
// stops the walk.
func (c *Client) GoTo(ctx context.Context, to Pos, options PathOptions, limit time.Duration) error {
	return c.do(ctx, "GoTo", with{"to": to, "options": options, "limit": limit.Seconds()})
}

// SetLook turns the player: degrees, down being a positive pitch.
func (c *Client) SetLook(ctx context.Context, pitch, yaw float32) error {
	return c.do(ctx, "SetLook", with{"pitch": pitch, "yaw": yaw})
}

// LookAt turns the player to a node.
func (c *Client) LookAt(ctx context.Context, pos Pos) error {
	return c.do(ctx, "LookAt", with{"pos": pos})
}

// SetViewRange changes how far, in map blocks, the server sends the world.
func (c *Client) SetViewRange(ctx context.Context, blocks uint8) error {
	return c.do(ctx, "SetViewRange", with{"blocks": blocks})
}

// SetHeldKeys says which keys the server is to see held.
func (c *Client) SetHeldKeys(ctx context.Context, keys Keys) error {
	return c.do(ctx, "SetHeldKeys", with{"keys": keys})
}

// Interaction.

// SetWieldIndex selects a slot of the hotbar, from 0.
func (c *Client) SetWieldIndex(ctx context.Context, slot uint16) error {
	return c.do(ctx, "SetWieldIndex", with{"slot": slot})
}

// WieldItem takes an item in hand and says which hotbar slot it is in.
func (c *Client) WieldItem(ctx context.Context, item string) (uint16, error) {
	return ask[uint16](ctx, c, "WieldItem", with{"item": item})
}

// Interact is the bare interaction.
func (c *Client) Interact(ctx context.Context, action InteractAction, pointed PointedThing) error {
	return c.do(ctx, "Interact", with{"action": action, "pointed": pointed})
}

// Dig digs a node, taking as long as the held tool needs, and says how the
// digging goes.
func (c *Client) Dig(ctx context.Context, pos Pos) (DigParams, error) {
	return ask[DigParams](ctx, c, "Dig", with{"pos": pos})
}

// StartDigging starts digging a node, from the side of above.
func (c *Client) StartDigging(ctx context.Context, pos, above Pos) error {
	return c.do(ctx, "StartDigging", with{"pos": pos, "above": above})
}

// FinishDigging says a node has been dug.
func (c *Client) FinishDigging(ctx context.Context, pos, above Pos) error {
	return c.do(ctx, "FinishDigging", with{"pos": pos, "above": above})
}

// StopDigging gives up digging.
func (c *Client) StopDigging(ctx context.Context) error {
	return c.do(ctx, "StopDigging", nil)
}

// Place places what is held at above, against under.
func (c *Client) Place(ctx context.Context, under, above Pos) error {
	return c.do(ctx, "Place", with{"under": under, "above": above})
}

// PlaceSneaking is [Client.Place] with the sneak key held.
func (c *Client) PlaceSneaking(ctx context.Context, under, above Pos) error {
	return c.do(ctx, "Place", with{"under": under, "above": above, "sneaking": true})
}

// PunchNode looks at a node and punches it.
func (c *Client) PunchNode(ctx context.Context, pos Pos) error {
	return c.do(ctx, "PunchNode", with{"pos": pos})
}

// RightClick looks at a node and right-clicks it, as to open a door.
func (c *Client) RightClick(ctx context.Context, pos Pos) error {
	return c.do(ctx, "RightClick", with{"pos": pos})
}

// Punch punches an object.
func (c *Client) Punch(ctx context.Context, object uint16) error {
	return c.do(ctx, "Punch", with{"object_id": object})
}

// InteractObject right-clicks an object.
func (c *Client) InteractObject(ctx context.Context, object uint16) error {
	return c.do(ctx, "InteractObject", with{"object_id": object})
}

// UseItem uses what is held, as the left button does.
func (c *Client) UseItem(ctx context.Context, pointed PointedThing) error {
	return c.do(ctx, "UseItem", with{"pointed": pointed})
}

// UseItemSneaking is [Client.UseItem] with the sneak key held.
func (c *Client) UseItemSneaking(ctx context.Context, pointed PointedThing) error {
	return c.do(ctx, "UseItem", with{"pointed": pointed, "sneaking": true})
}

// Activate right-clicks the air with what is held.
func (c *Client) Activate(ctx context.Context) error {
	return c.do(ctx, "Activate", nil)
}

// Respawn comes back after dying.
func (c *Client) Respawn(ctx context.Context) error {
	return c.do(ctx, "Respawn", nil)
}

// Inventories.

// InventoryAction moves, drops or crafts, between any inventories.
func (c *Client) InventoryAction(ctx context.Context, action InventoryAction) error {
	return c.do(ctx, "InventoryAction", with{"action": with{action.inventoryAction(): action}})
}

// MoveItems moves items between the player's own slots; a count of 0 is all of
// the stack.
func (c *Client) MoveItems(ctx context.Context, count uint16, fromList string, fromIndex uint32, toList string, toIndex uint32) error {
	return c.do(ctx, "MoveItems", with{
		"count": count, "from_list": fromList, "from_index": fromIndex,
		"to_list": toList, "to_index": toIndex,
	})
}

// DropItems drops items from the player's inventory.
func (c *Client) DropItems(ctx context.Context, count uint16, fromList string, fromIndex uint32) error {
	return c.do(ctx, "DropItems", with{"count": count, "from_list": fromList, "from_index": fromIndex})
}

// Craft crafts what is in the crafting grid, that many times.
func (c *Client) Craft(ctx context.Context, count uint16) error {
	return c.do(ctx, "Craft", with{"count": count})
}

// Inventory gives an inventory, or nil if the server has not sent it.
func (c *Client) Inventory(ctx context.Context, location InventoryLocation) (*Inventory, error) {
	return ask[*Inventory](ctx, c, "Inventory", with{"location": location})
}

// DetachedInventories names the detached inventories the server has sent.
func (c *Client) DetachedInventories(ctx context.Context) ([]string, error) {
	return ask[[]string](ctx, c, "DetachedInventories", nil)
}

// Forms.

// OpenForm reads a form: its parts, fields and buttons.
func (c *Client) OpenForm(ctx context.Context, formspec string) (Form, error) {
	return ask[Form](ctx, c, "OpenForm", with{"formspec": formspec})
}

func steps(all []FormStep) []any {
	named := make([]any, len(all))
	for i, step := range all {
		switch step.(type) {
		case KeyEnter, KeyUp, KeyDown, CloseForm, SubmitForm:
			named[i] = step.formStep()
		default:
			named[i] = with{step.formStep(): step}
		}
	}
	return named
}

// AnswerForm answers a form the server showed as a player would, step by step,
// and gives what was sent. A step that cannot be done sends nothing at all.
func (c *Client) AnswerForm(ctx context.Context, formname, formspec string, do ...FormStep) ([]Submission, error) {
	return ask[[]Submission](ctx, c, "AnswerForm",
		with{"formname": formname, "formspec": formspec, "steps": steps(do)})
}

// AnswerNodeForm answers the form of a node, such as a sign's; formname is
// usually empty.
func (c *Client) AnswerNodeForm(ctx context.Context, pos Pos, formname string, do ...FormStep) ([]Submission, error) {
	return ask[[]Submission](ctx, c, "AnswerNodeForm",
		with{"pos": pos, "formname": formname, "steps": steps(do)})
}

func submission(fields map[string]string) Submission {
	if fields == nil {
		fields = map[string]string{}
	}
	return Submission{Fields: fields}
}

// SendFormFields sends the fields of a form as they are.
func (c *Client) SendFormFields(ctx context.Context, formname string, fields map[string]string) error {
	return c.do(ctx, "SendFormFields", with{"formname": formname, "answer": submission(fields)})
}

// SendNodeFields sends fields to a node as they are.
func (c *Client) SendNodeFields(ctx context.Context, pos Pos, formname string, fields map[string]string) error {
	return c.do(ctx, "SendNodeFields",
		with{"pos": pos, "formname": formname, "answer": submission(fields)})
}

// InventoryFormspec is the form the inventory screen shows, or nil.
func (c *Client) InventoryFormspec(ctx context.Context) (*string, error) {
	return ask[*string](ctx, c, "InventoryFormspec", nil)
}

// FormspecPrepend is what the server puts before every form.
func (c *Client) FormspecPrepend(ctx context.Context) (string, error) {
	return ask[string](ctx, c, "FormspecPrepend", nil)
}

// The world.

// Node gives the node at a place, or nil if its block is not loaded.
func (c *Client) Node(ctx context.Context, pos Pos) (*NamedNode, error) {
	return ask[*NamedNode](ctx, c, "Node", with{"pos": pos})
}

// NodeMetadata gives what a node carries, such as a chest's contents, or nil.
func (c *Client) NodeMetadata(ctx context.Context, pos Pos) (*NodeMetadata, error) {
	return ask[*NodeMetadata](ctx, c, "NodeMetadata", with{"pos": pos})
}

// LoadedBlocks gives the positions of the loaded map blocks.
func (c *Client) LoadedBlocks(ctx context.Context) ([]Pos, error) {
	return ask[[]Pos](ctx, c, "LoadedBlocks", nil)
}

// Block gives a whole map block, by its position in blocks, or nil.
func (c *Client) Block(ctx context.Context, pos Pos) (*MapBlock, error) {
	return ask[*MapBlock](ctx, c, "Block", with{"pos": pos})
}

// NodeNames gives every node type the server has defined.
func (c *Client) NodeNames(ctx context.Context) ([]NodeName, error) {
	return ask[[]NodeName](ctx, c, "NodeNames", nil)
}

// ItemNames gives every item the server has defined.
func (c *Client) ItemNames(ctx context.Context) ([]string, error) {
	return ask[[]string](ctx, c, "ItemNames", nil)
}

// NodeDefinition says what a node type is, or nil if there is none.
func (c *Client) NodeDefinition(ctx context.Context, name string) (*NodeDefinition, error) {
	return ask[*NodeDefinition](ctx, c, "NodeDefinition", with{"name": name})
}

// ItemDefinition says what an item is, tool capabilities included, or nil.
func (c *Client) ItemDefinition(ctx context.Context, name string) (*ItemDefinition, error) {
	return ask[*ItemDefinition](ctx, c, "ItemDefinition", with{"name": name})
}

// HazardAt says how the node at a place hurts, or nil where nothing is loaded.
func (c *Client) HazardAt(ctx context.Context, pos Pos) (*Hazard, error) {
	return ask[*Hazard](ctx, c, "HazardAt", with{"pos": pos})
}

// DistanceToNode is how far a node is from the player's eyes, or nil if the
// player has no position.
func (c *Client) DistanceToNode(ctx context.Context, pos Pos) (*float32, error) {
	return ask[*float32](ctx, c, "DistanceToNode", with{"pos": pos})
}

// InReach says whether a node can be reached, or nil if the player has no
// position.
func (c *Client) InReach(ctx context.Context, pos Pos) (*bool, error) {
	return ask[*bool](ctx, c, "InReach", with{"pos": pos})
}

// DigParams says how digging a node with the held item would go.
func (c *Client) DigParams(ctx context.Context, pos Pos) (DigParams, error) {
	return ask[DigParams](ctx, c, "DigParams", with{"pos": pos})
}

// Objects and players.

// Objects gives every object the client knows of.
func (c *Client) Objects(ctx context.Context) ([]Object, error) {
	return ask[[]Object](ctx, c, "Objects", nil)
}

// Object gives one object, or nil.
func (c *Client) Object(ctx context.Context, id uint16) (*Object, error) {
	return ask[*Object](ctx, c, "Object", with{"id": id})
}

// ObjectPosition says where an object is, following what it is attached to, or
// nil.
func (c *Client) ObjectPosition(ctx context.Context, id uint16) (*Vec3, error) {
	return ask[*Vec3](ctx, c, "ObjectPosition", with{"id": id})
}

// PlayerObject gives the object of a player in sight, or nil.
func (c *Client) PlayerObject(ctx context.Context, name string) (*Object, error) {
	return ask[*Object](ctx, c, "PlayerObject", with{"name": name})
}

// Players names who is on the server.
func (c *Client) Players(ctx context.Context) ([]string, error) {
	return ask[[]string](ctx, c, "Players", nil)
}

// DroppedItems gives the items lying within radius nodes of a point, nearest
// first.
func (c *Client) DroppedItems(ctx context.Context, near Vec3, radius float32) ([]DroppedItem, error) {
	return ask[[]DroppedItem](ctx, c, "DroppedItems", with{"near": near, "radius": radius})
}

// The player.

// Player gives the bot's own player: position, health, privileges and so on.
func (c *Client) Player(ctx context.Context) (Player, error) {
	return ask[Player](ctx, c, "Player", nil)
}

// Status gives what the player can do right now: held item, reach and so on.
func (c *Client) Status(ctx context.Context) (Status, error) {
	return ask[Status](ctx, c, "Status", nil)
}

// State says where the session is.
func (c *Client) State(ctx context.Context) (State, error) {
	return ask[State](ctx, c, "State", nil)
}

// Long-term memory; the login must have set one up.

// FlushMemory writes what is waiting to be written.
func (c *Client) FlushMemory(ctx context.Context) error {
	return c.do(ctx, "FlushMemory", nil)
}

// RememberedNode gives the node last seen at a place, or nil.
func (c *Client) RememberedNode(ctx context.Context, pos Pos) (*RememberedNode, error) {
	return ask[*RememberedNode](ctx, c, "RememberedNode", with{"pos": pos})
}

// RememberedBlock gives a map block as last seen, by its position in blocks,
// or nil.
func (c *Client) RememberedBlock(ctx context.Context, pos Pos) (*RememberedBlock, error) {
	return ask[*RememberedBlock](ctx, c, "RememberedBlock", with{"pos": pos})
}

// RememberedBlocks says which blocks of a region are remembered.
func (c *Client) RememberedBlocks(ctx context.Context, region Region) ([]RememberedBlockSeen, error) {
	return ask[[]RememberedBlockSeen](ctx, c, "RememberedBlocks", with{"region": region})
}

// RememberedInventory gives the inventory last seen in a node, or nil.
func (c *Client) RememberedInventory(ctx context.Context, pos Pos) (*RememberedInventory, error) {
	return ask[*RememberedInventory](ctx, c, "RememberedInventory", with{"pos": pos})
}

// FindRememberedItems says in which nodes an item was last seen.
func (c *Client) FindRememberedItems(ctx context.Context, name string) ([]RememberedItem, error) {
	return ask[[]RememberedItem](ctx, c, "FindRememberedItems", with{"name": name})
}

// Media and long requests.

// MediaNames names the media files that have arrived.
func (c *Client) MediaNames(ctx context.Context) ([]string, error) {
	return ask[[]string](ctx, c, "MediaNames", nil)
}

// Media gives a media file that has arrived, or nil.
func (c *Client) Media(ctx context.Context, name string) (*Media, error) {
	return ask[*Media](ctx, c, "Media", with{"name": name})
}

// ViewerOptions says where viewers are accepted and what they must give. The
// zero value takes viewers on this computer only, at a port the system picks,
// with a token it makes.
type ViewerOptions struct {
	// Address is where to listen, such as "127.0.0.1:30500".
	Address string
	// Token is what a viewer must give.
	Token string
}

// AcceptViewers starts accepting viewers, in place of any accepted before,
// and says where they connect and with what. They are never sent the server
// password.
func (c *Client) AcceptViewers(ctx context.Context, options ViewerOptions) (ViewerAccess, error) {
	fields := with{}
	if options.Address != "" {
		fields["address"] = options.Address
	}
	if options.Token != "" {
		fields["token"] = options.Token
	}
	return ask[ViewerAccess](ctx, c, "AcceptViewers", fields)
}

// Activity tells viewers what the bot is doing, in the program's words.
func (c *Client) Activity(ctx context.Context, text string) error {
	return c.do(ctx, "Activity", with{"text": text})
}

// AllowControl allows a viewer to take control of the bot, or turns that off,
// which takes it from whoever has it. It is off until allowed, and off again
// after [Client.AcceptViewers]. Without viewers accepted it does nothing.
func (c *Client) AllowControl(ctx context.Context, allowed bool) error {
	return c.do(ctx, "AllowControl", with{"allowed": allowed})
}

// Pointed gives what the player points at, or nil for nothing.
func (c *Client) Pointed(ctx context.Context) (*Pointed, error) {
	return ask[*Pointed](ctx, c, "Pointed", with{})
}

// PointedToward is [Client.Pointed] for a look other than the player's, in
// degrees.
func (c *Client) PointedToward(ctx context.Context, pitch, yaw float32) (*Pointed, error) {
	return ask[*Pointed](ctx, c, "Pointed", with{"pitch": pitch, "yaw": yaw})
}

// ScreenshotOptions says what kind of picture [Client.Screenshot] takes. The
// zero value is a 960 by 600 picture in the first person, lit as the server
// says, with the player's screen drawn over the world.
type ScreenshotOptions struct {
	// ThirdPerson sees the player from behind.
	ThirdPerson bool
	// FullBright draws everything as bright as its texture.
	FullBright bool
	// HideHUD leaves out the crosshair, hotbar, the server's elements, chat
	// and the held item.
	HideHUD bool
	// Width and Height in pixels; 0 for the default.
	Width, Height int
}

// Screenshot saves a picture of what the client sees as a PNG file. The login
// must have a MediaCache folder, where the textures and models are read from.
// A relative path is from the program's working directory.
func (c *Client) Screenshot(ctx context.Context, path string, options ScreenshotOptions) error {
	fields := with{"path": path, "hud": !options.HideHUD}
	if options.ThirdPerson {
		fields["view"] = "ThirdPerson"
	}
	if options.FullBright {
		fields["light"] = "Full"
	}
	if options.Width != 0 {
		fields["width"] = options.Width
	}
	if options.Height != 0 {
		fields["height"] = options.Height
	}
	return c.do(ctx, "Screenshot", fields)
}

// CancelAll gives up every walk and command under way, and says how many there
// were. To give up just one, cancel its context.
func (c *Client) CancelAll(ctx context.Context) (int, error) {
	return ask[int](ctx, c, "Cancel", with{})
}
