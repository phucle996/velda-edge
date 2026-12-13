package rbac

import (
	"context"
	"fmt"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Service struct {
	repo        *Repository
	invalidator user.Invalidator
}

func NewService(repo *Repository, invalidator user.Invalidator) *Service {
	return &Service{
		repo:        repo,
		invalidator: invalidator,
	}
}

func (s *Service) ResolveUser(ctx context.Context, id string) (*user.User, error) {
	return s.repo.GetUser(ctx, id)
}

func canManageUser(actor user.Actor, target *user.User) bool {
	return actor.CanManageLevel(target.EffectiveLevel()) && actor.HasAllPermissions(target.Permissions)
}

func (s *Service) ListUsers(ctx context.Context, actor user.Actor) ([]user.User, error) {
	items, err := s.repo.ListUsers(ctx)
	if err != nil {
		return nil, err
	}
	visible := make([]user.User, 0, len(items))
	for _, u := range items {
		if actor.ID == u.ID || actor.CanManageLevel(u.EffectiveLevel()) {
			u.Manageable = actor.ID != u.ID && canManageUser(actor, &u)
			u.Permissions = nil
			visible = append(visible, u)
		}
	}
	return visible, nil
}

func (s *Service) CreateUser(ctx context.Context, actor user.Actor, username, password, roleName string, mustChange bool) (*user.User, error) {
	var ro *user.Role
	if roleName != "" {
		if !actor.HasPermission("roles:assign") {
			return nil, errx.Forbidden("forbidden", "missing required permission: roles:assign")
		}
		var err error
		ro, err = s.repo.GetRoleByName(ctx, roleName)
		if err != nil {
			return nil, err
		}
		if !actor.CanManageLevel(ro.Level) {
			return nil, errx.NotFound("role_not_found", fmt.Sprintf("role %q not found", roleName))
		}
		for _, p := range ro.Permissions {
			if !actor.HasPermission(p) {
				return nil, errx.Forbidden("privilege_escalation", fmt.Sprintf("cannot assign permission %q that you do not hold", p))
			}
		}
	}
	hash, err := user.HashPassword(password)
	if err != nil {
		return nil, errx.Internal("hash password", err)
	}
	return s.repo.CreateUser(ctx, errx.NewUUIDv7(), username, hash, ro, mustChange)
}

func (s *Service) UpdateUser(ctx context.Context, actor user.Actor, targetID string, roleName *string, enabled *bool, password *string, mustChange *bool) (*user.User, error) {
	if actor.ID == targetID {
		return nil, errx.Forbidden("forbidden", "insufficient permissions")
	}
	target, err := s.repo.GetUser(ctx, targetID)
	if err != nil {
		return nil, err
	}
	if !actor.CanManageLevel(target.EffectiveLevel()) {
		return nil, errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", targetID))
	}
	if !actor.HasAllPermissions(target.Permissions) {
		return nil, errx.Forbidden("privilege_escalation", "cannot manage a user holding permissions you do not have")
	}
	wantsAccountUpdate := enabled != nil || (password != nil && *password != "") || mustChange != nil
	if wantsAccountUpdate && !actor.HasPermission("users:update") {
		return nil, errx.Forbidden("forbidden", "missing required permission: users:update")
	}

	var roleSet bool
	var newRole *user.Role
	if roleName != nil && *roleName != target.Role {
		if !actor.HasPermission("roles:assign") {
			return nil, errx.Forbidden("forbidden", "missing required permission: roles:assign")
		}
		if *roleName != "" {
			ro, err := s.repo.GetRoleByName(ctx, *roleName)
			if err != nil {
				return nil, err
			}
			if !actor.CanManageLevel(ro.Level) {
				return nil, errx.NotFound("role_not_found", fmt.Sprintf("role %q not found", *roleName))
			}
			for _, p := range ro.Permissions {
				if !actor.HasPermission(p) {
					return nil, errx.Forbidden("privilege_escalation", fmt.Sprintf("cannot assign permission %q that you do not hold", p))
				}
			}
			newRole = ro
		}
		roleSet = true
	}

	var passHash *string
	if password != nil && *password != "" {
		hashed, err := user.HashPassword(*password)
		if err != nil {
			return nil, errx.Internal("hash password", err)
		}
		passHash = &hashed
	}
	revokeSessions := (enabled != nil && !*enabled) || passHash != nil
	u, err := s.repo.UpdateUser(ctx, targetID, roleSet, newRole, enabled, passHash, mustChange, revokeSessions)
	if err != nil {
		return nil, err
	}
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, "user:"+targetID)
	}
	u.Permissions = nil
	return u, nil
}

func (s *Service) DeleteUser(ctx context.Context, actor user.Actor, targetID string) error {
	if actor.ID == targetID {
		return errx.Forbidden("forbidden", "insufficient permissions")
	}
	target, err := s.repo.GetUser(ctx, targetID)
	if err != nil {
		return err
	}
	if !actor.CanManageLevel(target.EffectiveLevel()) {
		return errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", targetID))
	}
	if !actor.HasAllPermissions(target.Permissions) {
		return errx.Forbidden("privilege_escalation", "cannot manage a user holding permissions you do not have")
	}
	if err := s.repo.DeleteUser(ctx, targetID); err != nil {
		return err
	}
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, "user:"+targetID)
	}
	return nil
}

func (s *Service) ResetUserPassword(ctx context.Context, actor user.Actor, targetID, password string, mustChange bool) (*user.User, error) {
	target, err := s.repo.GetUser(ctx, targetID)
	if err != nil {
		return nil, err
	}
	if !actor.CanManageLevel(target.EffectiveLevel()) {
		return nil, errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", targetID))
	}
	if !actor.HasAllPermissions(target.Permissions) {
		return nil, errx.Forbidden("privilege_escalation", "cannot manage a user holding permissions you do not have")
	}
	hash, err := user.HashPassword(password)
	if err != nil {
		return nil, errx.Internal("hash password", err)
	}
	u, err := s.repo.UpdateUser(ctx, targetID, false, nil, nil, &hash, &mustChange, true)
	if err != nil {
		return nil, err
	}
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, "user:"+targetID)
	}
	u.Permissions = nil
	return u, nil
}

func (s *Service) ResetUser2FA(ctx context.Context, actor user.Actor, targetID string) error {
	target, err := s.repo.GetUser(ctx, targetID)
	if err != nil {
		return err
	}
	if !actor.CanManageLevel(target.EffectiveLevel()) {
		return errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", targetID))
	}
	if !actor.HasAllPermissions(target.Permissions) {
		return errx.Forbidden("privilege_escalation", "cannot manage a user holding permissions you do not have")
	}
	if !actor.HasAllPermissions(target.Permissions) {
		return errx.Forbidden("privilege_escalation", "cannot manage a user holding permissions you do not have")
	}
	if err := s.repo.DisableUserTOTP(ctx, targetID); err != nil {
		return err
	}
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, "user:"+targetID)
	}
	return nil
}

func (s *Service) ListRoles(ctx context.Context, actor user.Actor) ([]user.Role, error) {
	items, err := s.repo.ListRoles(ctx)
	if err != nil {
		return nil, err
	}
	visible := make([]user.Role, 0, len(items))
	for _, r := range items {
		if !actor.CanManageLevel(r.Level) {
			continue
		}
		assignable := true
		for _, p := range r.Permissions {
			if !actor.HasPermission(p) {
				assignable = false
				break
			}
		}
		r.Assignable = assignable
		r.Permissions = nil
		visible = append(visible, r)
	}
	return visible, nil
}

func (s *Service) GetRole(ctx context.Context, actor user.Actor, id string) (*user.Role, error) {
	ro, err := s.repo.GetRole(ctx, id)
	if err != nil {
		return nil, err
	}
	if !actor.CanManageLevel(ro.Level) {
		return nil, errx.NotFound("role_not_found", fmt.Sprintf("role %q not found", id))
	}
	for _, p := range ro.Permissions {
		if !actor.HasPermission(p) {
			return nil, errx.Forbidden("privilege_escalation", fmt.Sprintf("cannot assign permission %q that you do not hold", p))
		}
	}
	return ro, nil
}

func (s *Service) ListPermissions(actor user.Actor) []string {
	allowed := make([]string, 0, len(actor.Permissions))
	for _, p := range user.AllPermissions {
		if actor.HasPermission(p) {
			allowed = append(allowed, p)
		}
	}
	return allowed
}

func (s *Service) CreateRole(ctx context.Context, actor user.Actor, name, desc string, perms []string) (*user.Role, error) {
	level := actor.EffectiveLevel() + 1
	if level < 1 || level > user.MaxRoleLevel {
		return nil, errx.Forbidden("forbidden", "insufficient permissions")
	}
	for _, p := range perms {
		if !actor.HasPermission(p) {
			return nil, errx.Forbidden("privilege_escalation", fmt.Sprintf("cannot assign permission %q that you do not hold", p))
		}
	}
	ro, err := s.repo.CreateRole(ctx, errx.NewUUIDv7(), name, desc, level, perms)
	if err != nil {
		return nil, err
	}
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, "role:*")
	}
	ro.Permissions = nil
	return ro, nil
}

func (s *Service) UpdateRole(ctx context.Context, actor user.Actor, id, name, desc string, perms []string) (*user.Role, error) {
	existing, err := s.repo.GetRole(ctx, id)
	if err != nil {
		return nil, err
	}
	if !actor.CanManageLevel(existing.Level) {
		return nil, errx.NotFound("role_not_found", fmt.Sprintf("role %q not found", id))
	}
	for _, p := range existing.Permissions {
		if !actor.HasPermission(p) {
			return nil, errx.Forbidden("privilege_escalation", fmt.Sprintf("cannot assign permission %q that you do not hold", p))
		}
	}
	for _, p := range perms {
		if !actor.HasPermission(p) {
			return nil, errx.Forbidden("privilege_escalation", fmt.Sprintf("cannot assign permission %q that you do not hold", p))
		}
	}
	ro, err := s.repo.UpdateRole(ctx, existing.ID, name, desc, existing.Level, perms)
	if err != nil {
		return nil, err
	}
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, "role:*")
	}
	ro.Permissions = nil
	return ro, nil
}

func (s *Service) DeleteRole(ctx context.Context, actor user.Actor, id string) error {
	existing, err := s.repo.GetRole(ctx, id)
	if err != nil {
		return err
	}
	if !actor.CanManageLevel(existing.Level) {
		return errx.NotFound("role_not_found", fmt.Sprintf("role %q not found", id))
	}
	for _, p := range existing.Permissions {
		if !actor.HasPermission(p) {
			return errx.Forbidden("privilege_escalation", fmt.Sprintf("cannot assign permission %q that you do not hold", p))
		}
	}
	if err := s.repo.DeleteRole(ctx, existing.ID); err != nil {
		return err
	}
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, "role:*")
	}
	return nil
}

func (s *Service) ListOIDCProviders(ctx context.Context) ([]user.OIDCProvider, error) {
	return s.repo.ListOIDCProviders(ctx)
}

func (s *Service) CreateOIDCProvider(ctx context.Context, p user.OIDCProvider, clientSecret string) (*user.OIDCProvider, error) {
	return s.repo.CreateOIDCProvider(ctx, p, clientSecret)
}

func (s *Service) UpdateOIDCProvider(ctx context.Context, id string, p user.OIDCProvider, clientSecret *string) (*user.OIDCProvider, error) {
	return s.repo.UpdateOIDCProvider(ctx, id, p, clientSecret)
}

func (s *Service) DeleteOIDCProvider(ctx context.Context, id string) error {
	return s.repo.DeleteOIDCProvider(ctx, id)
}
