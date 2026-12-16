package errx

import (
	"encoding/json"
	"fmt"
	"io"
	"strings"

	"github.com/gin-gonic/gin"
)

const maxJSONBodyBytes = 4 << 20

func DecodeJSON(c *gin.Context, dst any) error {
	if ct := strings.ToLower(strings.TrimSpace(c.GetHeader("Content-Type"))); ct != "" {
		mediaType := strings.TrimSpace(strings.Split(ct, ";")[0])
		if mediaType != "application/json" && !strings.HasSuffix(mediaType, "+json") {
			return Validation("invalid_content_type", "Content-Type must be application/json")
		}
	}
	raw, err := io.ReadAll(io.LimitReader(c.Request.Body, maxJSONBodyBytes+1))
	if err != nil {
		return Validation("invalid_body", "failed to read request body")
	}
	if len(raw) > maxJSONBodyBytes {
		return Validation("body_too_large", "request body exceeds 4 MiB limit")
	}
	dec := json.NewDecoder(strings.NewReader(string(raw)))
	dec.DisallowUnknownFields()
	if err := dec.Decode(dst); err != nil {
		return Validation("invalid_json", fmt.Sprintf("invalid JSON payload: %v", err))
	}
	if err := dec.Decode(&struct{}{}); err != io.EOF {
		return Validation("invalid_json", "unexpected trailing tokens in JSON payload")
	}
	return nil
}
