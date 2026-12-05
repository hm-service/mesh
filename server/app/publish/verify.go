package publish

import (
	"errors"
	"net/url"
	"unicode/utf8"

	"mesh-server/signing"
	"mesh-server/text"
)

// maxAppURLRunes bounds a slot's download address before it is parsed.
const maxAppURLRunes = 2048

// validateSlotURL enforces the shape of a slot's download address: an absolute
// http(s) URL. slot is the field prefix ("app" or "launcher").
func validateSlotURL(slot, rawURL string) error {
	if rawURL == "" {
		return errors.New(text.Format(text.AppSlotURLRequired, slot))
	}
	if utf8.RuneCountInString(rawURL) > maxAppURLRunes {
		return errors.New(text.Format(text.AppSlotURLTooLong, slot, maxAppURLRunes))
	}
	u, err := url.Parse(rawURL)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" {
		return errors.New(text.Format(text.AppSlotURLInvalid, slot))
	}
	return nil
}

// checkReleaseSignatureShape rejects a signature that cannot be valid before the
// control plane downloads anything. A missing or truncated signature is an
// operator mistake, and making them wait for a 200 MB download to hear about it
// is a waste of their time and of the file server's bandwidth.
func checkReleaseSignatureShape(slot, signature string) error {
	if signature == "" {
		return errors.New(text.Format(text.AppReleaseSignatureMissing, slot))
	}
	if !signing.ValidShape(signature) {
		return errors.New(text.Format(text.AppReleaseSignatureMalformed, slot))
	}
	return nil
}

// verifySignature checks a publish request against the bytes just downloaded.
// A missing signature is reported on its own: "nothing signed this" and "this
// signature is for something else" send the operator to different places.
//
// This is an early-failure check, not a defence against a compromised control
// plane: whoever can write the release row can write the signature next to it.
// What it buys is that a mis-signed publish is refused here instead of silently
// becoming a package every device downloads and then rejects.
func (v *Verifier) verifySignature(slot, platform, version, sha256, signature string) error {
	if err := checkReleaseSignatureShape(slot, signature); err != nil {
		return err
	}
	if !signing.Verify(v.key, slot, platform, version, sha256, signature) {
		return errors.New(text.Format(text.AppReleaseSignatureInvalid, slot))
	}
	return nil
}
