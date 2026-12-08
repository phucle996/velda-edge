package main

import (
	"context"
	"crypto/tls"
	"errors"
	"log"
	"net/http"
	"os/signal"
	"syscall"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/audit"
	"github.com/phucle/velda-edge/control-plane/internal/auth"
	"github.com/phucle/velda-edge/control-plane/internal/changeops"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/console"
	"github.com/phucle/velda-edge/control-plane/internal/copilot"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/obs"
	"github.com/phucle/velda-edge/control-plane/internal/platform/config"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
)

func main() {
	cfg := config.Load()
	gin.SetMode(cfg.GinMode)

	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer stop()

	adminToken, err := auth.LoadStaticToken(cfg.AdminToken, cfg.AdminTokenFile)
	if err != nil {
		log.Fatalf("[ControlPlane] failed loading admin token: %v", err)
	}
	syncToken, err := auth.LoadStaticToken(cfg.SyncToken, cfg.SyncTokenFile)
	if err != nil {
		log.Fatalf("[ControlPlane] failed loading sync token: %v", err)
	}

	adminTLS, err := buildServerTLSConfig("admin", cfg.AdminTLSCertFile, cfg.AdminTLSKeyFile, "")
	if err != nil {
		log.Fatalf("[ControlPlane] invalid admin TLS config: %v", err)
	}
	syncTLS, err := buildServerTLSConfig("sync", cfg.SyncTLSCertFile, cfg.SyncTLSKeyFile, cfg.SyncTLSClientCA)
	if err != nil {
		log.Fatalf("[ControlPlane] invalid sync TLS config: %v", err)
	}

	store, err := db.Open(ctx, cfg.DatabaseURL, cfg.SQLitePath)
	if err != nil {
		log.Fatalf("[ControlPlane] storage initialization failed: %v", err)
	}
	defer store.Close()
	if store.IsPostgres() {
		log.Printf("[ControlPlane] storage=postgres (external HA mode with LISTEN/NOTIFY)")
	} else {
		log.Printf("[ControlPlane] storage=sqlite path=%q (single-node embedded mode; set VELDA_CP_DATABASE_URL=postgres://... for multi-replica HA)", store.DSN)
	}

	secrets := secretbox.NewWithFallbacks(cfg.SecretKey, cfg.SecretKeyPrev)

	authRepo := auth.NewRepository(store)
	authSvc := auth.NewService(authRepo, auth.Options{
		CookieSecure: cfg.CookieSecure,
		AdminToken:   adminToken,
		SyncToken:    syncToken,
		Secrets:      secrets,
	})
	defer authSvc.Close()
	if err := authSvc.Bootstrap(ctx, cfg.BootstrapUser, cfg.BootstrapPassword); err != nil {
		log.Fatalf("[ControlPlane] auth bootstrap failed: %v", err)
	}
	authSvc.StartInvalidationListener(ctx)

	auditRepo := audit.NewRepository(store, audit.Options{
		RetentionDays: cfg.AuditRetentionDays,
	})
	auditRepo.Start(ctx)
	defer auditRepo.Close()
	listenerRepo := listener.NewRepository(store)
	upstreamRepo := upstream.NewRepository(store)
	tlsRepo := tlspkg.NewRepository(store)
	etpRepo := etp.NewRepository(store)
	pluginRepo := plugin.NewRepository(store)
	routeRepo := route.NewRepository(store)

	syncSvc := syncbranch.NewService(store, listenerRepo, upstreamRepo, tlsRepo, etpRepo, pluginRepo, routeRepo)
	syncSvc.SetSecrets(secrets)
	if err := syncSvc.LoadActiveCache(ctx); err != nil {
		log.Fatalf("[ControlPlane] load active release cache failed: %v", err)
	}
	syncSvc.StartReplicaListener(ctx)

	configSvc := configops.NewService(store, syncSvc, listenerRepo, upstreamRepo, tlsRepo, etpRepo, pluginRepo, routeRepo)
	configSvc.SetSecrets(secrets)
	changeSvc := changeops.NewService(store, syncSvc, configSvc)
	obsSvc := obs.NewService(store, secrets)
	copilotSvc := copilot.NewService(store, secrets, copilot.EnvDefaults{
		Provider: cfg.AIProvider,
		Endpoint: cfg.AIEndpoint,
		Model:    cfg.AIModel,
		APIKey:   cfg.AIAPIKey,
	}, syncSvc, configSvc)

	mw := middleware.Set{
		Admin: authSvc.AdminMiddleware(),
		Sync:  authSvc.SyncMiddleware(),
		Perm:  authSvc.RequirePermissions,
	}

	recordAudit := func(_ context.Context, e middleware.AuditEvent) {
		auditRepo.Enqueue(audit.Entry{
			RequestID:  e.RequestID,
			ActorID:    e.ActorID,
			ActorName:  e.ActorName,
			Method:     e.Method,
			Path:       e.Path,
			StatusCode: e.StatusCode,
			RemoteIP:   e.RemoteIP,
			DurationMs: e.DurationMs,
		})
	}

	adminRouter := gin.New()
	adminRouter.Use(gin.Recovery(), middleware.AccessLog("admin", recordAudit))
	adminRouter.GET("/healthz", func(c *gin.Context) {
		c.JSON(http.StatusOK, gin.H{"status": "ok", "plane": "admin"})
	})
	adminRouter.GET("/metrics", func(c *gin.Context) {
		c.Data(http.StatusOK, "text/plain; version=0.0.4; charset=utf-8", []byte(syncSvc.RenderMetrics(c.Request.Context())))
	})

	v1 := adminRouter.Group("/api/v1")
	auth.RegisterRoutes(v1, authSvc, mw)
	audit.RegisterRoutes(v1, auditRepo, mw)
	listener.RegisterRoutes(v1, listenerRepo, mw)
	upstream.RegisterRoutes(v1, upstreamRepo, secrets, mw)
	route.RegisterRoutes(v1, routeRepo, mw)
	plugin.RegisterRoutes(v1, pluginRepo, secrets, mw)
	tlspkg.RegisterRoutes(v1, tlsRepo, secrets, mw)
	etp.RegisterRoutes(v1, etpRepo, secrets, mw)
	syncbranch.RegisterAdminRoutes(v1, syncSvc, mw)
	configops.RegisterRoutes(v1, configSvc, mw)
	changeops.RegisterRoutes(v1, changeSvc, mw)
	obs.RegisterRoutes(v1, obsSvc, mw)
	copilot.RegisterRoutes(v1, copilotSvc, mw)
	console.RegisterRoutes(adminRouter)

	syncRouter := gin.New()
	syncRouter.Use(gin.Recovery(), middleware.AccessLog("sync", nil))
	syncbranch.RegisterSyncRoutes(syncRouter, syncSvc, mw.Sync)

	adminSrv := &http.Server{
		Addr:              cfg.AdminAddr,
		Handler:           adminRouter,
		TLSConfig:         adminTLS,
		ReadHeaderTimeout: 10 * time.Second,
		IdleTimeout:       60 * time.Second,
	}
	syncSrv := &http.Server{
		Addr:              cfg.SyncAddr,
		Handler:           syncRouter,
		TLSConfig:         syncTLS,
		ReadHeaderTimeout: 10 * time.Second,
		IdleTimeout:       60 * time.Second,
	}

	errCh := make(chan error, 2)
	go servePlane("admin+ui", adminSrv, adminTLS, errCh)
	go servePlane("sync", syncSrv, syncTLS, errCh)

	if syncToken == "" && syncTLS == nil {
		log.Printf("[ControlPlane] WARNING: Sync port %s running without TLS or VELDA_CP_SYNC_TOKEN (dev mode only)", cfg.SyncAddr)
	}

	select {
	case <-ctx.Done():
		log.Printf("[ControlPlane] shutdown signal received")
	case err := <-errCh:
		log.Printf("[ControlPlane] server error: %v", err)
		stop()
	}

	shutCtx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	_ = adminSrv.Shutdown(shutCtx)
	_ = syncSrv.Shutdown(shutCtx)
	auditRepo.Close()
	log.Printf("[ControlPlane] stopped cleanly")
}

func servePlane(name string, srv *http.Server, tlsCfg *tls.Config, errCh chan<- error) {
	mode := "http"
	if tlsCfg != nil {
		if tlsCfg.ClientAuth == tls.RequireAndVerifyClientCert {
			mode = "mtls"
		} else {
			mode = "https"
		}
	}
	log.Printf("[ControlPlane] listening %s plane on %s (%s)", name, srv.Addr, mode)

	var err error
	if tlsCfg != nil {
		err = srv.ListenAndServeTLS("", "")
	} else {
		err = srv.ListenAndServe()
	}
	if err != nil && !errors.Is(err, http.ErrServerClosed) {
		errCh <- err
	}
}
