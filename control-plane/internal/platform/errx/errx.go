package errx

import (
	"context"
	"errors"
	"fmt"
	"net/http"

	"github.com/gin-gonic/gin"
)

type ErrorKind int

const (
	KindValidation ErrorKind = iota + 1
	KindUnauthorized
	KindForbidden
	KindNotFound
	KindConflict
	KindPreconditionFailed
	KindTooManyRequests
	KindBadGateway
	KindGatewayTimeout
	KindInternal
)

type APIError struct {
	Kind    ErrorKind
	Code    string
	Message string
	Details any
}

func (e *APIError) Error() string { return e.Message }

func Validation(code, msg string) error {
	return &APIError{Kind: KindValidation, Code: code, Message: msg}
}

func Unauthorized(code, msg string) error {
	return &APIError{Kind: KindUnauthorized, Code: code, Message: msg}
}

func Forbidden(code, msg string) error {
	return &APIError{Kind: KindForbidden, Code: code, Message: msg}
}

func NotFound(code, msg string) error {
	return &APIError{Kind: KindNotFound, Code: code, Message: msg}
}

func Conflict(code, msg string, details any) error {
	return &APIError{Kind: KindConflict, Code: code, Message: msg, Details: details}
}

func PreconditionFailed(code, msg string) error {
	return &APIError{Kind: KindPreconditionFailed, Code: code, Message: msg}
}

func TooManyRequests(code, msg string) error {
	return &APIError{Kind: KindTooManyRequests, Code: code, Message: msg}
}

func BadGateway(code, msg string) error {
	return &APIError{Kind: KindBadGateway, Code: code, Message: msg}
}

func GatewayTimeout(code, msg string) error {
	return &APIError{Kind: KindGatewayTimeout, Code: code, Message: msg}
}

func Internal(msg string, err error) error {
	if err != nil {
		if errors.Is(err, context.DeadlineExceeded) {
			return GatewayTimeout("request_timeout", fmt.Sprintf("%s: request timed out", msg))
		}
		return &APIError{Kind: KindInternal, Code: "internal_error", Message: fmt.Sprintf("%s: %v", msg, err)}
	}
	return &APIError{Kind: KindInternal, Code: "internal_error", Message: msg}
}

var kindStatus = [...]int{
	KindValidation:         http.StatusBadRequest,
	KindUnauthorized:       http.StatusUnauthorized,
	KindForbidden:          http.StatusForbidden,
	KindNotFound:           http.StatusNotFound,
	KindConflict:           http.StatusConflict,
	KindPreconditionFailed: http.StatusPreconditionFailed,
	KindTooManyRequests:    http.StatusTooManyRequests,
	KindBadGateway:         http.StatusBadGateway,
	KindGatewayTimeout:     http.StatusGatewayTimeout,
	KindInternal:           http.StatusInternalServerError,
}

func Write(c *gin.Context, err error) {
	var ae *APIError
	if errors.As(err, &ae) {
		status := http.StatusInternalServerError
		if int(ae.Kind) > 0 && int(ae.Kind) < len(kindStatus) {
			status = kindStatus[ae.Kind]
		}
		payload := gin.H{"error": ae.Code, "message": ae.Message}
		if ae.Details != nil {
			payload["details"] = ae.Details
		}
		c.JSON(status, payload)
		return
	}
	if errors.Is(err, context.DeadlineExceeded) {
		c.JSON(http.StatusGatewayTimeout, gin.H{"error": "request_timeout", "message": "request timed out"})
		return
	}
	c.JSON(http.StatusInternalServerError, gin.H{"error": "internal_error", "message": err.Error()})
}
