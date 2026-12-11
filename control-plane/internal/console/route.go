package console

import (
	"bytes"
	"compress/gzip"
	"embed"
	"io/fs"
	"mime"
	"net/http"
	"path"
	"strconv"
	"strings"
	"sync"

	"github.com/gin-gonic/gin"
)

//go:embed all:dist
var distFS embed.FS

func RegisterRoutes(r *gin.Engine) {
	sub, err := fs.Sub(distFS, "dist")
	if err != nil {
		return
	}
	registerFS(r, sub)
}

func registerFS(r *gin.Engine, sub fs.FS) {
	fileServer := http.FileServer(http.FS(sub))
	var gzCache sync.Map

	serveAsset := func(c *gin.Context, name string, cacheControl string) bool {
		raw, err := fs.ReadFile(sub, name)
		if err != nil {
			return false
		}
		if cacheControl != "" {
			c.Header("Cache-Control", cacheControl)
		}
		contentType := assetContentType(name, raw)
		if isCompressible(name) && len(raw) >= 512 && acceptsGzip(c.GetHeader("Accept-Encoding")) {
			c.Header("Vary", "Accept-Encoding")
			if gz := getOrCompress(&gzCache, name, raw); len(gz) > 0 && len(gz) < len(raw) {
				c.Header("Content-Encoding", "gzip")
				c.Header("Content-Length", strconv.Itoa(len(gz)))
				if c.Request.Method == http.MethodHead {
					c.Header("Content-Type", contentType)
					c.Status(http.StatusOK)
					return true
				}
				c.Data(http.StatusOK, contentType, gz)
				return true
			}
		}
		if name == "index.html" {
			c.Data(http.StatusOK, contentType, raw)
			return true
		}
		fileServer.ServeHTTP(c.Writer, c.Request)
		return true
	}

	r.NoRoute(func(c *gin.Context) {
		reqPath := c.Request.URL.Path
		if strings.HasPrefix(reqPath, "/api/") || reqPath == "/api" {
			c.JSON(http.StatusNotFound, gin.H{"error": "not_found", "message": "endpoint not found"})
			return
		}
		if c.Request.Method != http.MethodGet && c.Request.Method != http.MethodHead {
			c.Status(http.StatusMethodNotAllowed)
			return
		}

		cleaned := strings.TrimPrefix(path.Clean(reqPath), "/")
		if cleaned != "" && cleaned != "." {
			if info, err := fs.Stat(sub, cleaned); err == nil && !info.IsDir() {
				cc := ""
				if strings.HasPrefix(cleaned, "assets/") {
					cc = "public, max-age=31536000, immutable"
				}
				if serveAsset(c, cleaned, cc) {
					return
				}
			}
		}

		if !serveAsset(c, "index.html", "no-cache") {
			c.Status(http.StatusNotFound)
		}
	})
}

func isCompressible(name string) bool {
	switch strings.ToLower(path.Ext(name)) {
	case ".js", ".mjs", ".css", ".html", ".svg", ".json", ".txt", ".xml":
		return true
	default:
		return false
	}
}

func acceptsGzip(header string) bool {
	return strings.Contains(strings.ToLower(header), "gzip")
}

func assetContentType(name string, raw []byte) string {
	switch strings.ToLower(path.Ext(name)) {
	case ".js", ".mjs":
		return "text/javascript; charset=utf-8"
	case ".css":
		return "text/css; charset=utf-8"
	case ".html":
		return "text/html; charset=utf-8"
	case ".svg":
		return "image/svg+xml"
	case ".json":
		return "application/json; charset=utf-8"
	}
	if ct := mime.TypeByExtension(path.Ext(name)); ct != "" {
		return ct
	}
	return http.DetectContentType(raw)
}

func getOrCompress(cache *sync.Map, key string, raw []byte) []byte {
	if v, ok := cache.Load(key); ok {
		return v.([]byte)
	}
	var buf bytes.Buffer
	zw, err := gzip.NewWriterLevel(&buf, gzip.BestCompression)
	if err != nil {
		return nil
	}
	if _, err := zw.Write(raw); err != nil {
		return nil
	}
	if err := zw.Close(); err != nil {
		return nil
	}
	out := buf.Bytes()
	cache.Store(key, out)
	return out
}
