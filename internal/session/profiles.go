package session

import (
	"encoding/json"
	"errors"
	"strings"
)

// Profile is one runtime profile from the official `profiles()` API. The ID
// (e.g. "Default") is the stable binding identifier passed to createTaskSpace
// as `{profileId}`; Name is the human display name (which may be a personal
// name and can be shared by multiple profiles).
type Profile struct {
	ID        string
	Name      string
	IsDefault bool
}

// ParseProfiles parses the runtime "profiles" op payload. Accepted shapes:
//
//	{"profiles":[{"id":"Default","name":"Display","isDefault":true}]}
//	{"profiles":["Default"]}
//	[{"id":"Default","name":"Display"}]
//	["Default"]
//
// Legacy snake_case `is_default` is accepted as well. When only a name is
// present it is used as both ID and name.
func ParseProfiles(data json.RawMessage) ([]Profile, error) {
	if len(strings.TrimSpace(string(data))) == 0 {
		return nil, errors.New("empty profiles payload")
	}
	var rawList []json.RawMessage
	var wrapped struct {
		Profiles []json.RawMessage `json:"profiles"`
	}
	if err := json.Unmarshal(data, &wrapped); err == nil && wrapped.Profiles != nil {
		rawList = wrapped.Profiles
	} else if err := json.Unmarshal(data, &rawList); err != nil {
		return nil, errors.New("profiles payload must contain a profiles array")
	}
	profiles := make([]Profile, 0, len(rawList))
	for _, item := range rawList {
		var s string
		if err := json.Unmarshal(item, &s); err == nil {
			s = strings.TrimSpace(s)
			if s != "" {
				profiles = append(profiles, Profile{ID: s, Name: s})
			}
			continue
		}
		var obj struct {
			ID             *string `json:"id"`
			Name           *string `json:"name"`
			IsDefault      *bool   `json:"isDefault"`
			IsDefaultSnake *bool   `json:"is_default"`
		}
		if err := json.Unmarshal(item, &obj); err != nil {
			return nil, errors.New("profile entry is not an object or string")
		}
		id := ""
		if obj.ID != nil {
			id = strings.TrimSpace(*obj.ID)
		}
		name := ""
		if obj.Name != nil {
			name = strings.TrimSpace(*obj.Name)
		}
		if id == "" && name == "" {
			return nil, errors.New("profile entry has neither id nor name")
		}
		if id == "" {
			id = name
		}
		if name == "" {
			name = id
		}
		isDefault := false
		if obj.IsDefault != nil {
			isDefault = *obj.IsDefault
		} else if obj.IsDefaultSnake != nil {
			isDefault = *obj.IsDefaultSnake
		}
		profiles = append(profiles, Profile{ID: id, Name: name, IsDefault: isDefault})
	}
	return profiles, nil
}

// CreatedProfile is the runtime profile returned by createProfile(name).
type CreatedProfile struct {
	ID   string
	Name string
}

// ParseCreatedProfile parses the runtime "profile_create" op payload.
// Accepted shapes:
//
//	{"id":"profile-1","name":"Display"}
//	{"profile":{"id":"profile-1","name":"Display"}}
//
// ID is required; an empty Name falls back to ID.
func ParseCreatedProfile(data json.RawMessage) (CreatedProfile, error) {
	if len(strings.TrimSpace(string(data))) == 0 {
		return CreatedProfile{}, errors.New("empty profile payload")
	}
	var wrapped struct {
		ID      *string         `json:"id"`
		Name    *string         `json:"name"`
		Profile json.RawMessage `json:"profile"`
	}
	if err := json.Unmarshal(data, &wrapped); err != nil {
		return CreatedProfile{}, errors.New("profile payload must be a JSON object")
	}
	idRaw, nameRaw := wrapped.ID, wrapped.Name
	if idRaw == nil && len(strings.TrimSpace(string(wrapped.Profile))) > 0 {
		var inner struct {
			ID   *string `json:"id"`
			Name *string `json:"name"`
		}
		if err := json.Unmarshal(wrapped.Profile, &inner); err != nil {
			return CreatedProfile{}, errors.New("created profile payload has invalid profile object")
		}
		idRaw, nameRaw = inner.ID, inner.Name
	}
	id := ""
	if idRaw != nil {
		id = strings.TrimSpace(*idRaw)
	}
	name := ""
	if nameRaw != nil {
		name = strings.TrimSpace(*nameRaw)
	}
	if id == "" {
		return CreatedProfile{}, errors.New("created profile payload missing id")
	}
	if name == "" {
		name = id
	}
	return CreatedProfile{ID: id, Name: name}, nil
}

// ParseProfileNames returns the profile IDs (compatibility helper).
func ParseProfileNames(data json.RawMessage) ([]string, error) {
	profiles, err := ParseProfiles(data)
	if err != nil {
		return nil, err
	}
	names := make([]string, 0, len(profiles))
	for _, p := range profiles {
		names = append(names, p.ID)
	}
	return names, nil
}

// ResolveProfile resolves a stored/input binding against the runtime profiles.
//
//   - An exact profile ID match resolves without migration.
//   - A legacy binding equal to a display Name migrates only when exactly one
//     runtime profile has that display name (migrated=true).
//   - A display name shared by multiple profiles is reported ambiguous and is
//     never migrated.
//   - No match returns resolved="" (not found).
func ResolveProfile(profiles []Profile, binding string) (resolved string, migrated bool, ambiguous bool) {
	binding = strings.TrimSpace(binding)
	if binding == "" {
		return "", false, false
	}
	for _, p := range profiles {
		if p.ID == binding {
			return p.ID, false, false
		}
	}
	var matches []Profile
	for _, p := range profiles {
		if p.Name == binding {
			matches = append(matches, p)
		}
	}
	switch len(matches) {
	case 0:
		return "", false, false
	case 1:
		return matches[0].ID, matches[0].ID != binding, false
	default:
		return "", false, true
	}
}
