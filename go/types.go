package ferrisluanti

// What the library tells: the same as its Rust types, which have the fuller
// description of each field.

import "encoding/json"

// Pos is a node's position, or a map block's (16 nodes each).
type Pos struct {
	X int16 `json:"x"`
	Y int16 `json:"y"`
	Z int16 `json:"z"`
}

// Vec3 is a point or a direction, in nodes.
type Vec3 struct {
	X float32 `json:"x"`
	Y float32 `json:"y"`
	Z float32 `json:"z"`
}

// Vec2 is a pair of coordinates, as a form places things.
type Vec2 struct {
	X float32 `json:"x"`
	Y float32 `json:"y"`
}

// Size is a width and a height in a form.
type Size struct {
	W float32 `json:"w"`
	H float32 `json:"h"`
}

// Color is a color with its opacity.
type Color struct {
	A uint8 `json:"a"`
	R uint8 `json:"r"`
	G uint8 `json:"g"`
	B uint8 `json:"b"`
}

// Node is a node of the map: its type's id and two parameters.
type Node struct {
	Content uint16 `json:"content"`
	Param1  uint8  `json:"param1"`
	Param2  uint8  `json:"param2"`
}

// NamedNode is a node with its type's name.
type NamedNode struct {
	Name    string `json:"name"`
	Content uint16 `json:"content"`
	Param1  uint8  `json:"param1"`
	Param2  uint8  `json:"param2"`
}

// NodeName is one of the node types the server has defined.
type NodeName struct {
	ID   uint16 `json:"id"`
	Name string `json:"name"`
}

// ItemStack is a stack of items; an empty slot has no name.
type ItemStack struct {
	Name     string           `json:"name"`
	Count    uint16           `json:"count"`
	Wear     uint16           `json:"wear"`
	Metadata map[string]Bytes `json:"metadata"`
}

// InventoryList is a named list of slots, such as "main".
type InventoryList struct {
	Name  string      `json:"name"`
	Width uint32      `json:"width"`
	Items []ItemStack `json:"items"`
}

// Inventory is an inventory's lists.
type Inventory struct {
	Lists []InventoryList `json:"lists"`
}

// List is the list with this name, or nil.
func (i *Inventory) List(name string) *InventoryList {
	for n := range i.Lists {
		if i.Lists[n].Name == name {
			return &i.Lists[n]
		}
	}
	return nil
}

// NodeMetadata is what a node carries besides, such as a chest's contents.
type NodeMetadata struct {
	Fields    map[string]Bytes `json:"fields"`
	Private   []string         `json:"private"`
	Inventory Inventory        `json:"inventory"`
}

// MapBlock is 16×16×16 nodes.
type MapBlock struct {
	Underground      bool                 `json:"underground"`
	Generated        bool                 `json:"generated"`
	LightingComplete uint16               `json:"lighting_complete"`
	Nodes            []Node               `json:"nodes"`
	Metadata         map[int]NodeMetadata `json:"metadata"`
}

// Movement is the server's settings for how a player moves.
type Movement struct {
	AccelerationDefault  float32 `json:"acceleration_default"`
	AccelerationAir      float32 `json:"acceleration_air"`
	AccelerationFast     float32 `json:"acceleration_fast"`
	SpeedWalk            float32 `json:"speed_walk"`
	SpeedCrouch          float32 `json:"speed_crouch"`
	SpeedFast            float32 `json:"speed_fast"`
	SpeedClimb           float32 `json:"speed_climb"`
	SpeedJump            float32 `json:"speed_jump"`
	LiquidFluidity       float32 `json:"liquid_fluidity"`
	LiquidFluiditySmooth float32 `json:"liquid_fluidity_smooth"`
	LiquidSink           float32 `json:"liquid_sink"`
	Gravity              float32 `json:"gravity"`
}

// PhysicsOverride is what a game has changed about a player's movement.
type PhysicsOverride struct {
	Speed                float32 `json:"speed"`
	Jump                 float32 `json:"jump"`
	Gravity              float32 `json:"gravity"`
	Sneak                bool    `json:"sneak"`
	SneakGlitch          bool    `json:"sneak_glitch"`
	NewMove              bool    `json:"new_move"`
	SpeedClimb           float32 `json:"speed_climb"`
	SpeedCrouch          float32 `json:"speed_crouch"`
	LiquidFluidity       float32 `json:"liquid_fluidity"`
	LiquidFluiditySmooth float32 `json:"liquid_fluidity_smooth"`
	LiquidSink           float32 `json:"liquid_sink"`
	AccelerationDefault  float32 `json:"acceleration_default"`
	AccelerationAir      float32 `json:"acceleration_air"`
	SpeedFast            float32 `json:"speed_fast"`
	AccelerationFast     float32 `json:"acceleration_fast"`
	SpeedWalk            float32 `json:"speed_walk"`
}

// Player is the bot's own player. A nil field is one the server has not told.
type Player struct {
	Position        *Vec3     `json:"position"`
	Speed           Vec3      `json:"speed"`
	Pitch           float32   `json:"pitch"`
	Yaw             float32   `json:"yaw"`
	FOV             float32   `json:"fov"`
	ViewRange       uint8     `json:"view_range"`
	HP              *uint16   `json:"hp"`
	Breath          *uint16   `json:"breath"`
	Privileges      []string  `json:"privileges"`
	WieldIndex      uint16    `json:"wield_index"`
	HotbarItemcount uint8     `json:"hotbar_itemcount"`
	Movement        *Movement `json:"movement"`
	OnGround        bool      `json:"on_ground"`
}

// Keys are the keys a player holds.
type Keys struct {
	Up    bool `json:"up"`
	Down  bool `json:"down"`
	Left  bool `json:"left"`
	Right bool `json:"right"`
	Jump  bool `json:"jump"`
	Aux1  bool `json:"aux1"`
	Sneak bool `json:"sneak"`
	Dig   bool `json:"dig"`
	Place bool `json:"place"`
	Zoom  bool `json:"zoom"`
}

// Status is what the player is and can do right now.
type Status struct {
	ServerProtocol  *uint16          `json:"server_protocol"`
	QueuedChat      int              `json:"queued_chat"`
	HotbarSize      int              `json:"hotbar_size"`
	WieldedItem     *ItemStack       `json:"wielded_item"`
	EyeHeight       float32          `json:"eye_height"`
	Reach           *float32         `json:"reach"`
	Attached        bool             `json:"attached"`
	PhysicsOverride *PhysicsOverride `json:"physics_override"`
	HeldKeys        Keys             `json:"held_keys"`
}

// State is where the session is.
type State string

// The states. While logging in it is "Authenticating(...)".
const (
	StateAwaitingHello State = "AwaitingHello"
	StateJoining       State = "Joining"
	StateReady         State = "Ready"
	StateDenied        State = "Denied"
	StateFailed        State = "Failed"
)

// UnmarshalJSON reads a state.
func (s *State) UnmarshalJSON(text []byte) error {
	name, err := unmarshalNamed(text)
	*s = State(name)
	return err
}

// MarshalJSON writes a state.
func (s State) MarshalJSON() ([]byte, error) { return marshalNamed(string(s)) }

// DenyReason is why a server refused a player.
type DenyReason string

// The reasons; one this package does not know is "Unknown(n)".
const (
	WrongPassword    DenyReason = "WrongPassword"
	UnexpectedData   DenyReason = "UnexpectedData"
	Singleplayer     DenyReason = "Singleplayer"
	WrongVersion     DenyReason = "WrongVersion"
	WrongCharsInName DenyReason = "WrongCharsInName"
	WrongName        DenyReason = "WrongName"
	TooManyUsers     DenyReason = "TooManyUsers"
	EmptyPassword    DenyReason = "EmptyPassword"
	AlreadyConnected DenyReason = "AlreadyConnected"
	ServerFail       DenyReason = "ServerFail"
	CustomString     DenyReason = "CustomString"
	Shutdown         DenyReason = "Shutdown"
	Crash            DenyReason = "Crash"
)

// UnmarshalJSON reads a reason.
func (r *DenyReason) UnmarshalJSON(text []byte) error {
	name, err := unmarshalNamed(text)
	*r = DenyReason(name)
	return err
}

// MarshalJSON writes a reason.
func (r DenyReason) MarshalJSON() ([]byte, error) { return marshalNamed(string(r)) }

// Hazard is how a node hurts a player in it.
type Hazard struct {
	DamagePerSecond uint32 `json:"damage_per_second"`
	Drowning        uint8  `json:"drowning"`
}

// DigParams is how digging a node with the held item would go.
type DigParams struct {
	Diggable  bool    `json:"diggable"`
	Time      float32 `json:"time"`
	Wear      uint32  `json:"wear"`
	MainGroup string  `json:"main_group"`
}

// DroppedItem is items lying in the world.
type DroppedItem struct {
	ID       uint16 `json:"id"`
	Name     string `json:"name"`
	Count    uint16 `json:"count"`
	Position Vec3   `json:"position"`
}

// CommandFailure is one of the server's own refusals of a command.
type CommandFailure string

// The refusals.
const (
	CommandUnknown      CommandFailure = "Unknown"
	CommandNoPermission CommandFailure = "NoPermission"
	CommandBadUsage     CommandFailure = "BadUsage"
	CommandEmpty        CommandFailure = "Empty"
)

// CommandReply is a command's answer.
type CommandReply struct {
	Lines   []string        `json:"lines"`
	Failure *CommandFailure `json:"failure"`
}

// CommandInfo is a command the server lists.
type CommandInfo struct {
	ModName     string `json:"mod_name"`
	Name        string `json:"name"`
	Params      string `json:"params"`
	Allowed     bool   `json:"allowed"`
	Description string `json:"description"`
}

// Form is what is needed to answer a form.
type Form struct {
	Formspec Formspec `json:"formspec"`
	Inputs   []string `json:"inputs"`
	Buttons  []string `json:"buttons"`
	// Actions are the links that can be clicked, by the name of their text.
	Actions map[string][]string `json:"actions"`
}

// Formspec is a form read into its parts.
type Formspec struct {
	Version         uint32            `json:"version"`
	Size            *Pair[Size, bool] `json:"size"`
	Position        *Vec2             `json:"position"`
	Anchor          *Vec2             `json:"anchor"`
	Padding         *Vec2             `json:"padding"`
	RealCoordinates *bool             `json:"real_coordinates"`
	NoPrepend       bool              `json:"no_prepend"`
	AllowClose      bool              `json:"allow_close"`
	CloseOnEnter    map[string]bool   `json:"close_on_enter"`
	EnterAfterEdit  map[string]bool   `json:"enter_after_edit"`
	Elements        []Element         `json:"elements"`
}

// Element is one thing in a form: what it is, such as "Button", and its parts
// as JSON.
type Element struct {
	Kind string
	Data json.RawMessage
}

// UnmarshalJSON reads an element.
func (e *Element) UnmarshalJSON(text []byte) error {
	var one map[string]json.RawMessage
	if err := json.Unmarshal(text, &one); err != nil {
		return err
	}
	for kind, data := range one {
		e.Kind, e.Data = kind, data
	}
	return nil
}

// MarshalJSON writes an element.
func (e Element) MarshalJSON() ([]byte, error) {
	return json.Marshal(map[string]json.RawMessage{e.Kind: e.Data})
}

// Submission is the fields a form sends.
type Submission struct {
	Fields map[string]string `json:"fields"`
}

// RememberedNode is a node as long-term memory last saw it.
type RememberedNode struct {
	Name     string        `json:"name"`
	Metadata *NodeMetadata `json:"metadata"`
	// LastSeen is in Unix seconds.
	LastSeen uint64 `json:"last_seen"`
}

// RememberedBlock is a map block as last seen.
type RememberedBlock struct {
	LastSeen uint64   `json:"last_seen"`
	Block    MapBlock `json:"block"`
}

// RememberedBlockSeen says that a block is remembered, and since when.
type RememberedBlockSeen struct {
	Pos      Pos    `json:"pos"`
	LastSeen uint64 `json:"last_seen"`
}

// RememberedInventory is a node's inventory as last seen.
type RememberedInventory struct {
	Inventory Inventory `json:"inventory"`
	LastSeen  uint64    `json:"last_seen"`
}

// RememberedItem is a node an item was last seen in.
type RememberedItem struct {
	Position Pos    `json:"position"`
	Count    uint64 `json:"count"`
	LastSeen uint64 `json:"last_seen"`
}

// ViewerAccess is where viewers connect and what they must give.
type ViewerAccess struct {
	Address string `json:"address"`
	Token   string `json:"token"`
}

// Media is a media file that has arrived.
type Media struct {
	SHA1 string `json:"sha1"`
	// Path is where the file is, if the login set a media cache.
	Path *string `json:"path"`
}

type departure struct {
	UnsentChat int `json:"unsent_chat"`
}
