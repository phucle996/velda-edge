package configops

import (
	"context"
	"fmt"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type iamRekeyStats struct {
	Roles         int
	Users         int
	APITokens     int
	OIDCProviders int
	Sessions      int
	Identities    int
}

func rekeyIAM(ctx context.Context, tx *db.Tx, box *secretbox.Box, now any) (iamRekeyStats, error) {
	var stats iamRekeyStats
	if box == nil || !box.Enabled() {
		return stats, nil
	}

	type row2 struct {
		id string
		b  []byte
		b2 []byte
		s  string
	}

	var roles []row2
	if rows, err := tx.Query(ctx, `SELECT id, payload FROM iam_roles`); err == nil {
		for rows.Next() {
			var r row2
			if rows.Scan(&r.id, &r.b) == nil {
				roles = append(roles, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range roles {
		rec, err := user.OpenRecord[user.RoleRecord](box, user.TableRoles, r.id, r.b)
		if err != nil {
			return stats, fmt.Errorf("rekey role %s: %w", r.id, err)
		}
		nextBlob, err := user.SealRecord(box, user.TableRoles, r.id, rec)
		if err != nil {
			return stats, err
		}
		idx := box.BlindIndex(user.IdxDomainRole, rec.Name)
		if _, err := tx.Exec(ctx, `UPDATE iam_roles SET name_idx = ?, payload = ?, updated_at = ? WHERE id = ?`, idx, nextBlob, now, r.id); err != nil {
			return stats, err
		}
		stats.Roles++
	}

	var users []row2
	if rows, err := tx.Query(ctx, `SELECT id, payload, avatar_payload FROM iam_users`); err == nil {
		for rows.Next() {
			var r row2
			if rows.Scan(&r.id, &r.b, &r.b2) == nil {
				users = append(users, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range users {
		rec, err := user.OpenRecord[user.UserRecord](box, user.TableUsers, r.id, r.b)
		if err != nil {
			return stats, fmt.Errorf("rekey user %s: %w", r.id, err)
		}
		if rec.TOTPSecret != "" {
			if plain, err := box.Open(rec.TOTPSecret); err == nil {
				rec.TOTPSecret = plain
			}
		}
		nextBlob, err := user.SealRecord(box, user.TableUsers, r.id, rec)
		if err != nil {
			return stats, err
		}
		var nextAvatar []byte
		if len(r.b2) > 0 {
			plain, err := box.OpenBlob(r.b2, user.AAD(user.TableUsersAvatar, r.id))
			if err != nil {
				return stats, fmt.Errorf("rekey user avatar %s: %w", r.id, err)
			}
			nextAvatar, err = box.SealBlob(plain, user.AAD(user.TableUsersAvatar, r.id))
			if err != nil {
				return stats, err
			}
		}
		idx := box.BlindIndex(user.IdxDomainUser, rec.Username)
		if _, err := tx.Exec(ctx, `UPDATE iam_users SET username_idx = ?, payload = ?, avatar_payload = ?, updated_at = ? WHERE id = ?`, idx, nextBlob, nextAvatar, now, r.id); err != nil {
			return stats, err
		}
		stats.Users++
	}

	var tokens []row2
	if rows, err := tx.Query(ctx, `SELECT id, payload FROM iam_api_tokens`); err == nil {
		for rows.Next() {
			var r row2
			if rows.Scan(&r.id, &r.b) == nil {
				tokens = append(tokens, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range tokens {
		rec, err := user.OpenRecord[user.APITokenRecord](box, user.TableAPITokens, r.id, r.b)
		if err != nil {
			return stats, fmt.Errorf("rekey api token %s: %w", r.id, err)
		}
		nextBlob, err := user.SealRecord(box, user.TableAPITokens, r.id, rec)
		if err != nil {
			return stats, err
		}
		idx := box.BlindIndex(user.IdxDomainAPIKey, rec.APIKey)
		if _, err := tx.Exec(ctx, `UPDATE iam_api_tokens SET key_idx = ?, payload = ? WHERE id = ?`, idx, nextBlob, r.id); err != nil {
			return stats, err
		}
		stats.APITokens++
	}

	var providers []row2
	if rows, err := tx.Query(ctx, `SELECT id, payload FROM iam_oidc_providers`); err == nil {
		for rows.Next() {
			var r row2
			if rows.Scan(&r.id, &r.b) == nil {
				providers = append(providers, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range providers {
		rec, err := user.OpenRecord[user.OIDCProviderRecord](box, user.TableOIDCProviders, r.id, r.b)
		if err != nil {
			return stats, fmt.Errorf("rekey oidc provider %s: %w", r.id, err)
		}
		if rec.ClientSecret != "" {
			if plain, err := box.Open(rec.ClientSecret); err == nil {
				rec.ClientSecret = plain
			}
		}
		nextBlob, err := user.SealRecord(box, user.TableOIDCProviders, r.id, rec)
		if err != nil {
			return stats, err
		}
		idx := box.BlindIndex(user.IdxDomainOIDCSlug, rec.Slug)
		if _, err := tx.Exec(ctx, `UPDATE iam_oidc_providers SET slug_idx = ?, payload = ?, updated_at = ? WHERE id = ?`, idx, nextBlob, now, r.id); err != nil {
			return stats, err
		}
		stats.OIDCProviders++
	}

	var sessions []row2
	if rows, err := tx.Query(ctx, `SELECT id, payload FROM iam_sessions`); err == nil {
		for rows.Next() {
			var r row2
			if rows.Scan(&r.id, &r.b) == nil {
				sessions = append(sessions, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range sessions {
		nextBlob, _, err := box.ReSealBlob(r.b, user.AAD(user.TableSessions, r.id))
		if err != nil {
			continue
		}
		if _, err := tx.Exec(ctx, `UPDATE iam_sessions SET payload = ? WHERE id = ?`, nextBlob, r.id); err != nil {
			return stats, err
		}
		stats.Sessions++
	}

	var idents []row2
	if rows, err := tx.Query(ctx, `SELECT id, provider_id, payload FROM iam_user_identities`); err == nil {
		for rows.Next() {
			var r row2
			if rows.Scan(&r.id, &r.s, &r.b) == nil {
				idents = append(idents, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range idents {
		rec, err := user.OpenRecord[user.UserIdentityRecord](box, user.TableUserIdentities, r.id, r.b)
		if err != nil {
			return stats, fmt.Errorf("rekey identity %s: %w", r.id, err)
		}
		nextBlob, err := user.SealRecord(box, user.TableUserIdentities, r.id, rec)
		if err != nil {
			return stats, err
		}
		idx := box.BlindIndex(user.IdxDomainOIDCSub, r.s+":"+rec.Subject)
		if _, err := tx.Exec(ctx, `UPDATE iam_user_identities SET subject_idx = ?, payload = ? WHERE id = ?`, idx, nextBlob, r.id); err != nil {
			return stats, err
		}
		stats.Identities++
	}

	return stats, nil
}
