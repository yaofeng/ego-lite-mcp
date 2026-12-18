package policy

import (
	"encoding/json"
	"fmt"
	"math"
	"sync"
)

var schemaCache sync.Map // tool name -> map[string]any

func parsedSchema(spec ToolSpec) (map[string]any, error) {
	if v, ok := schemaCache.Load(spec.Name); ok {
		if m, ok := v.(map[string]any); ok {
			return m, nil
		}
	}
	var m map[string]any
	if err := json.Unmarshal(spec.InputSchema, &m); err != nil {
		return nil, err
	}
	schemaCache.Store(spec.Name, m)
	return m, nil
}

// ValidateArgs validates tool arguments against the tool's JSON schema
// (additionalProperties:false, required, type, enum, ranges, array limits).
func ValidateArgs(spec ToolSpec, args json.RawMessage) *ToolError {
	schema, err := parsedSchema(spec)
	if err != nil {
		return ToolErr("internal_error", "invalid tool schema: "+err.Error())
	}
	if len(args) == 0 {
		args = json.RawMessage(`{}`)
	}
	var value any
	if err := json.Unmarshal(args, &value); err != nil {
		return ToolErr("invalid_params", "arguments are not valid JSON")
	}
	if err := validateValue(schema, value, "params"); err != nil {
		return ToolErr("invalid_params", err.Error())
	}
	return nil
}

func validateValue(schema map[string]any, value any, path string) error {
	if schema == nil {
		return nil
	}
	if wantType, ok := schema["type"].(string); ok {
		if err := checkType(wantType, value, path); err != nil {
			return err
		}
	}
	if enumRaw, ok := schema["enum"].([]any); ok {
		found := false
		for _, allowed := range enumRaw {
			if fmt.Sprint(allowed) == fmt.Sprint(value) {
				found = true
				break
			}
		}
		if !found {
			return fmt.Errorf("%s: value %v is not in enum", path, value)
		}
	}
	switch v := value.(type) {
	case map[string]any:
		props, _ := schema["properties"].(map[string]any)
		if required, ok := schema["required"].([]any); ok {
			for _, r := range required {
				key, _ := r.(string)
				if _, present := v[key]; !present {
					return fmt.Errorf("%s: missing required field %q", path, key)
				}
			}
		}
		if ap, ok := schema["additionalProperties"].(bool); ok && !ap {
			for key := range v {
				if props == nil {
					return fmt.Errorf("%s: unexpected field %q", path, key)
				}
				if _, allowed := props[key]; !allowed {
					return fmt.Errorf("%s: unexpected field %q", path, key)
				}
			}
		}
		for key, sub := range props {
			if child, present := v[key]; present {
				subSchema, ok := sub.(map[string]any)
				if !ok {
					continue
				}
				if err := validateValue(subSchema, child, path+"."+key); err != nil {
					return err
				}
			}
		}
	case []any:
		if minItems, ok := number(schema["minItems"]); ok && float64(len(v)) < minItems {
			return fmt.Errorf("%s: array has %d items, minimum is %v", path, len(v), minItems)
		}
		if maxItems, ok := number(schema["maxItems"]); ok && float64(len(v)) > maxItems {
			return fmt.Errorf("%s: array has %d items, maximum is %v", path, len(v), maxItems)
		}
		if itemSchema, ok := schema["items"].(map[string]any); ok {
			for i, item := range v {
				if err := validateValue(itemSchema, item, fmt.Sprintf("%s[%d]", path, i)); err != nil {
					return err
				}
			}
		}
	case string:
		if minLen, ok := number(schema["minLength"]); ok && float64(len([]rune(v))) < minLen {
			return fmt.Errorf("%s: string shorter than %v", path, minLen)
		}
		if maxLen, ok := number(schema["maxLength"]); ok && float64(len([]rune(v))) > maxLen {
			return fmt.Errorf("%s: string longer than %v", path, maxLen)
		}
	case float64:
		if min, ok := number(schema["minimum"]); ok && v < min {
			return fmt.Errorf("%s: value %v below minimum %v", path, v, min)
		}
		if max, ok := number(schema["maximum"]); ok && v > max {
			return fmt.Errorf("%s: value %v above maximum %v", path, v, max)
		}
	}
	return nil
}

func checkType(want string, value any, path string) error {
	ok := false
	switch want {
	case "object":
		_, ok = value.(map[string]any)
	case "array":
		_, ok = value.([]any)
	case "string":
		_, ok = value.(string)
	case "boolean":
		_, ok = value.(bool)
	case "integer":
		f, isNum := value.(float64)
		ok = isNum && math.Trunc(f) == f
	case "number":
		_, ok = value.(float64)
	case "null":
		ok = value == nil
	default:
		return nil
	}
	if !ok {
		return fmt.Errorf("%s: expected %s", path, want)
	}
	return nil
}

func number(v any) (float64, bool) {
	f, ok := v.(float64)
	return f, ok
}
