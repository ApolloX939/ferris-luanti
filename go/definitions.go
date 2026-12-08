package ferrisluanti

// What the server says its nodes and items are, and the objects it shows.

import "encoding/json"

// NodeDefinition is what a node type is.
type NodeDefinition struct {
	Name                    string           `json:"name"`
	Groups                  map[string]int16 `json:"groups"`
	ParamType               string           `json:"param_type"`
	ParamType2              string           `json:"param_type_2"`
	DrawType                string           `json:"draw_type"`
	Mesh                    string           `json:"mesh"`
	VisualScale             float32          `json:"visual_scale"`
	Tiles                   []TileDef        `json:"tiles"`
	OverlayTiles            []TileDef        `json:"overlay_tiles"`
	SpecialTiles            []TileDef        `json:"special_tiles"`
	Alpha                   string           `json:"alpha"`
	Color                   Color            `json:"color"`
	PaletteName             string           `json:"palette_name"`
	Waving                  uint8            `json:"waving"`
	ConnectSides            uint8            `json:"connect_sides"`
	ConnectsToIDs           []uint16         `json:"connects_to_ids"`
	PostEffectColor         Color            `json:"post_effect_color"`
	PostEffectColorShaded   bool             `json:"post_effect_color_shaded"`
	Leveled                 uint8            `json:"leveled"`
	LeveledMax              uint8            `json:"leveled_max"`
	LightPropagates         bool             `json:"light_propagates"`
	SunlightPropagates      bool             `json:"sunlight_propagates"`
	LightSource             uint8            `json:"light_source"`
	IsGroundContent         bool             `json:"is_ground_content"`
	Walkable                bool             `json:"walkable"`
	Pointable               string           `json:"pointable"`
	Diggable                bool             `json:"diggable"`
	Climbable               bool             `json:"climbable"`
	BuildableTo             bool             `json:"buildable_to"`
	Rightclickable          bool             `json:"rightclickable"`
	DamagePerSecond         uint32           `json:"damage_per_second"`
	LiquidType              string           `json:"liquid_type"`
	LiquidMovePhysics       bool             `json:"liquid_move_physics"`
	LiquidAlternativeFlow   string           `json:"liquid_alternative_flowing"`
	LiquidAlternativeSource string           `json:"liquid_alternative_source"`
	LiquidViscosity         uint8            `json:"liquid_viscosity"`
	LiquidRenewable         bool             `json:"liquid_renewable"`
	LiquidRange             uint8            `json:"liquid_range"`
	Drowning                uint8            `json:"drowning"`
	Floodable               bool             `json:"floodable"`
	MoveResistance          uint8            `json:"move_resistance"`
	NodeBox                 NodeBox          `json:"node_box"`
	SelectionBox            NodeBox          `json:"selection_box"`
	CollisionBox            NodeBox          `json:"collision_box"`
	SoundFootstep           SoundSpec        `json:"sound_footstep"`
	SoundDig                SoundSpec        `json:"sound_dig"`
	SoundDug                SoundSpec        `json:"sound_dug"`
	LegacyFacedirSimple     bool             `json:"legacy_facedir_simple"`
	LegacyWallmounted       bool             `json:"legacy_wallmounted"`
	NodeDigPrediction       string           `json:"node_dig_prediction"`
}

// TileDef is how one face of a node looks.
type TileDef struct {
	Name               string        `json:"name"`
	Animation          TileAnimation `json:"animation"`
	BackfaceCulling    bool          `json:"backface_culling"`
	TileableHorizontal bool          `json:"tileable_horizontal"`
	TileableVertical   bool          `json:"tileable_vertical"`
	Color              *Color        `json:"color"`
	Scale              uint8         `json:"scale"`
	AlignStyle         string        `json:"align_style"`
}

// VerticalFrames is an animation whose frames are one above another.
type VerticalFrames struct {
	AspectW uint16  `json:"aspect_w"`
	AspectH uint16  `json:"aspect_h"`
	Length  float32 `json:"length"`
}

// Sheet2d is an animation whose frames are in a grid.
type Sheet2d struct {
	FramesW     uint8   `json:"frames_w"`
	FramesH     uint8   `json:"frames_h"`
	FrameLength float32 `json:"frame_length"`
}

// TileAnimation is how a texture moves; with both nil it does not.
type TileAnimation struct {
	VerticalFrames *VerticalFrames `json:"VerticalFrames,omitzero"`
	Sheet2d        *Sheet2d        `json:"Sheet2d,omitzero"`
}

// MarshalJSON writes an animation.
func (a TileAnimation) MarshalJSON() ([]byte, error) {
	if a == (TileAnimation{}) {
		return []byte(`"None"`), nil
	}
	type fields TileAnimation
	return json.Marshal(fields(a))
}

// UnmarshalJSON reads an animation.
func (a *TileAnimation) UnmarshalJSON(text []byte) error {
	*a = TileAnimation{}
	if string(text) == `"None"` {
		return nil
	}
	type fields TileAnimation
	return json.Unmarshal(text, (*fields)(a))
}

// Box is a box, from one corner to the other.
type Box struct {
	Min Vec3 `json:"min"`
	Max Vec3 `json:"max"`
}

// WallMountedBox is a node's boxes by the side it is mounted on.
type WallMountedBox struct {
	Top    Box `json:"top"`
	Bottom Box `json:"bottom"`
	Side   Box `json:"side"`
}

// ConnectedBoxes is a node's boxes by what it connects to.
type ConnectedBoxes struct {
	Fixed              []Box `json:"fixed"`
	ConnectTop         []Box `json:"connect_top"`
	ConnectBottom      []Box `json:"connect_bottom"`
	ConnectFront       []Box `json:"connect_front"`
	ConnectLeft        []Box `json:"connect_left"`
	ConnectBack        []Box `json:"connect_back"`
	ConnectRight       []Box `json:"connect_right"`
	DisconnectedTop    []Box `json:"disconnected_top"`
	DisconnectedBottom []Box `json:"disconnected_bottom"`
	DisconnectedFront  []Box `json:"disconnected_front"`
	DisconnectedLeft   []Box `json:"disconnected_left"`
	DisconnectedBack   []Box `json:"disconnected_back"`
	DisconnectedRight  []Box `json:"disconnected_right"`
	Disconnected       []Box `json:"disconnected"`
	DisconnectedSides  []Box `json:"disconnected_sides"`
}

// NodeBox is a node's shape; with every field nil it is a whole cube.
type NodeBox struct {
	Fixed       []Box           `json:"Fixed,omitzero"`
	Leveled     []Box           `json:"Leveled,omitzero"`
	WallMounted *WallMountedBox `json:"WallMounted,omitzero"`
	Connected   *ConnectedBoxes `json:"Connected,omitzero"`
}

// MarshalJSON writes a shape.
func (b NodeBox) MarshalJSON() ([]byte, error) {
	if b.Fixed == nil && b.Leveled == nil && b.WallMounted == nil && b.Connected == nil {
		return []byte(`"Regular"`), nil
	}
	type fields NodeBox
	return json.Marshal(fields(b))
}

// UnmarshalJSON reads a shape.
func (b *NodeBox) UnmarshalJSON(text []byte) error {
	*b = NodeBox{}
	if string(text) == `"Regular"` {
		return nil
	}
	type fields NodeBox
	return json.Unmarshal(text, (*fields)(b))
}

// SoundSpec names a sound and how to play it.
type SoundSpec struct {
	Name  string  `json:"name"`
	Gain  float32 `json:"gain"`
	Pitch float32 `json:"pitch"`
	Fade  float32 `json:"fade"`
}

// ItemDefinition is what an item is.
type ItemDefinition struct {
	ItemType                  string            `json:"item_type"`
	Name                      string            `json:"name"`
	Description               string            `json:"description"`
	ShortDescription          string            `json:"short_description"`
	InventoryImage            ItemImage         `json:"inventory_image"`
	WieldImage                ItemImage         `json:"wield_image"`
	InventoryOverlay          ItemImage         `json:"inventory_overlay"`
	WieldOverlay              ItemImage         `json:"wield_overlay"`
	WieldScale                Vec3              `json:"wield_scale"`
	StackMax                  int16             `json:"stack_max"`
	Usable                    bool              `json:"usable"`
	LiquidsPointable          bool              `json:"liquids_pointable"`
	ToolCapabilities          *ToolCapabilities `json:"tool_capabilities"`
	Groups                    map[string]int16  `json:"groups"`
	NodePlacementPrediction   string            `json:"node_placement_prediction"`
	SoundPlace                SoundSpec         `json:"sound_place"`
	SoundPlaceFailed          SoundSpec         `json:"sound_place_failed"`
	SoundUse                  SoundSpec         `json:"sound_use"`
	SoundUseAir               SoundSpec         `json:"sound_use_air"`
	Range                     float32           `json:"range"`
	PaletteImage              string            `json:"palette_image"`
	Color                     Color             `json:"color"`
	PlaceParam2               *uint8            `json:"place_param2"`
	WallmountedRotateVertical bool              `json:"wallmounted_rotate_vertical"`
	TouchInteraction          TouchInteraction  `json:"touch_interaction"`
	Pointabilities            *Pointabilities   `json:"pointabilities"`
	WearBar                   *WearBar          `json:"wear_bar"`
}

// ItemImage is a picture of an item.
type ItemImage struct {
	Name      string        `json:"name"`
	Animation TileAnimation `json:"animation"`
}

// ToolGroupCap is how a tool digs one group of nodes.
type ToolGroupCap struct {
	Uses     int16 `json:"uses"`
	MaxLevel int16 `json:"max_level"`
	// Times is the seconds a node of each rating takes.
	Times []Pair[int16, float32] `json:"times"`
}

// ToolCapabilities is what a tool can do.
type ToolCapabilities struct {
	FullPunchInterval float32                 `json:"full_punch_interval"`
	MaxDropLevel      int16                   `json:"max_drop_level"`
	GroupCaps         map[string]ToolGroupCap `json:"group_caps"`
	DamageGroups      map[string]int16        `json:"damage_groups"`
	PunchAttackUses   uint16                  `json:"punch_attack_uses"`
}

// TouchInteraction is how an item is used on a touchscreen.
type TouchInteraction struct {
	PointedNothing string `json:"pointed_nothing"`
	PointedNode    string `json:"pointed_node"`
	PointedObject  string `json:"pointed_object"`
}

// Pointabilities is what an item can point at, beyond what is usual.
type Pointabilities struct {
	Nodes        map[string]string `json:"nodes"`
	NodeGroups   map[string]string `json:"node_groups"`
	Objects      map[string]string `json:"objects"`
	ObjectGroups map[string]string `json:"object_groups"`
}

// WearBar is how a tool's wear is drawn.
type WearBar struct {
	BlendLinear bool                   `json:"blend_linear"`
	Stops       []Pair[float32, Color] `json:"stops"`
}

// Object is a player, a mob, a dropped item or the like.
type Object struct {
	ID              uint16                     `json:"id"`
	Name            string                     `json:"name"`
	IsPlayer        bool                       `json:"is_player"`
	Position        Vec3                       `json:"position"`
	Velocity        Vec3                       `json:"velocity"`
	Acceleration    Vec3                       `json:"acceleration"`
	Rotation        Vec3                       `json:"rotation"`
	HP              uint16                     `json:"hp"`
	Properties      *ObjectProperties          `json:"properties"`
	Attachment      *Attachment                `json:"attachment"`
	Animations      []Pair[TrackID, Animation] `json:"animations"`
	Bones           map[string]BoneOverride    `json:"bones"`
	TextureModifier string                     `json:"texture_modifier"`
	Sprite          *Sprite                    `json:"sprite"`
	Children        []uint16                   `json:"children"`
	ArmorGroups     []Pair[string, int16]      `json:"armor_groups"`
	PhysicsOverride *PhysicsOverride           `json:"physics_override"`
}

// ObjectProperties is how an object looks and behaves.
type ObjectProperties struct {
	HPMax                          uint16   `json:"hp_max"`
	Physical                       bool     `json:"physical"`
	CollisionBox                   Box      `json:"collision_box"`
	SelectionBox                   Box      `json:"selection_box"`
	Pointable                      string   `json:"pointable"`
	Visual                         string   `json:"visual"`
	VisualSize                     Vec3     `json:"visual_size"`
	Textures                       []string `json:"textures"`
	SpriteDiv                      [2]int16 `json:"sprite_div"`
	InitialSpriteBasePos           [2]int16 `json:"initial_sprite_base_pos"`
	IsVisible                      bool     `json:"is_visible"`
	MakesFootstepSound             bool     `json:"makes_footstep_sound"`
	AutomaticRotate                float32  `json:"automatic_rotate"`
	Mesh                           string   `json:"mesh"`
	Colors                         []Color  `json:"colors"`
	CollideWithObjects             bool     `json:"collide_with_objects"`
	StepHeight                     float32  `json:"step_height"`
	AutomaticFaceMovementDir       bool     `json:"automatic_face_movement_dir"`
	AutomaticFaceMovementDirOffset float32  `json:"automatic_face_movement_dir_offset"`
	BackfaceCulling                bool     `json:"backface_culling"`
	Nametag                        string   `json:"nametag"`
	NametagColor                   Color    `json:"nametag_color"`
	AutomaticFaceMovementMaxPerSec float32  `json:"automatic_face_movement_max_rotation_per_sec"`
	Infotext                       string   `json:"infotext"`
	WieldItem                      string   `json:"wield_item"`
	Glow                           int8     `json:"glow"`
	BreathMax                      uint16   `json:"breath_max"`
	EyeHeight                      float32  `json:"eye_height"`
	ZoomFOV                        float32  `json:"zoom_fov"`
	UseTextureAlpha                bool     `json:"use_texture_alpha"`
	DamageTextureModifier          string   `json:"damage_texture_modifier"`
	Shaded                         bool     `json:"shaded"`
	ShowOnMinimap                  *bool    `json:"show_on_minimap"`
	NametagBgcolor                 *Color   `json:"nametag_bgcolor"`
	RotateSelectionBox             bool     `json:"rotate_selection_box"`
	// Node is the content id and parameters, for a node shown as an object.
	Node            [3]uint16 `json:"node"`
	NametagFontSize *uint32   `json:"nametag_font_size"`
	NametagScaleZ   bool      `json:"nametag_scale_z"`
	StepUpMode      uint8     `json:"step_up_mode"`
}

// Attachment is what an object is fixed to.
type Attachment struct {
	Parent       uint16 `json:"parent"`
	Bone         string `json:"bone"`
	Position     Vec3   `json:"position"`
	Rotation     Vec3   `json:"rotation"`
	ForceVisible bool   `json:"force_visible"`
}

// TrackID names an animation, by a number or a word.
type TrackID struct {
	Number *uint16 `json:"Number,omitzero"`
	Name   *string `json:"Name,omitzero"`
}

// Animation is an animation of an object's model.
type Animation struct {
	FrameRange   Vec2     `json:"frame_range"`
	FPS          float32  `json:"fps"`
	Blend        float32  `json:"blend"`
	Looping      bool     `json:"looping"`
	Priority     int32    `json:"priority"`
	CurrentFrame *float32 `json:"current_frame"`
}

// BoneProperty is one change to a bone.
type BoneProperty struct {
	Vector        Vec3    `json:"vector"`
	Absolute      bool    `json:"absolute"`
	Interpolation float32 `json:"interpolation"`
}

// BoneOverride is the changes to a bone.
type BoneOverride struct {
	Position BoneProperty `json:"position"`
	Rotation BoneProperty `json:"rotation"`
	Scale    BoneProperty `json:"scale"`
}

// Sprite is which part of a sheet of pictures is shown.
type Sprite struct {
	Base             [2]int16 `json:"base"`
	Frames           uint16   `json:"frames"`
	FrameLength      float32  `json:"frame_length"`
	SelectByYawPitch bool     `json:"select_by_yaw_pitch"`
}
