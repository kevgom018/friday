# Signs Friday's programs on macOS, so that an approval in the keychain outlives an update
# (docs/decisions/0045-signed-programs-on-macos.md). install.sh sources this file.
#
# Without a signature, every build is a new program to macOS and it asks again for each
# key. With one, a build counts as the same program if its identifier and the team in the
# certificate are the same.
#
# Nothing here prints whose certificate it is, and a problem never stops the install.

# The certificates that can sign now, a line each: SHA-1, team, last day (YYYY-MM-DD).
signing_certificates() {
    local certificates hash pem team last
    certificates="$(security find-certificate -a -Z -p 2>/dev/null)" || return 0
    security find-identity -v -p codesigning 2>/dev/null |
        awk '/"(Apple Development|Developer ID Application)/ { print $2 }' | sort -u |
        while read -r hash; do
            pem="$(awk -v hash="$hash" '/^SHA-1 hash:/ { found = ($3 == hash) }
                found && /BEGIN CERT/, /END CERT/' <<<"$certificates")"
            team="$(/usr/bin/openssl x509 -noout -subject -nameopt multiline <<<"$pem" 2>/dev/null |
                awk '/organizationalUnitName/ { print $3; exit }')"
            last="$(/usr/bin/openssl x509 -noout -enddate <<<"$pem" 2>/dev/null)"
            last="$(date -j -f "%b %e %T %Y %Z" "${last#notAfter=}" +%Y-%m-%d 2>/dev/null)" || last=""
            # Only a plain team identifier goes into the requirement below.
            [[ "$team" =~ ^[A-Z0-9]{10}$ ]] && [ -n "$last" ] && echo "$hash $team $last"
        done || true
}

teams_in() { awk 'NF { print $2 }' <<<"$1" | sort -u; }

# Picks the certificate: sets sign_hash and sign_team, and signing_note to what the user
# should know. $1 is the installed fridayd: its team goes first, because the approvals
# that the user gave belong to it. FRIDAY_SIGN_WITH is the start of a certificate's SHA-1,
# or "none".
choose_certificate() {
    local installed="$1" wanted="${FRIDAY_SIGN_WITH:-}" found team answer last
    sign_hash="" sign_team="" signing_note=""
    if [ "$wanted" = none ]; then
        signing_note="Friday isn't signed (FRIDAY_SIGN_WITH=none), so macOS asks again for each key after every update."
        return 0
    fi
    found="$(signing_certificates)"
    if [ -n "$wanted" ]; then
        found="$(awk -v start="$wanted" 'index($1, toupper(start)) == 1' <<<"$found")"
        if [ -z "$found" ]; then
            signing_note="Friday isn't signed: no valid certificate starts with FRIDAY_SIGN_WITH. macOS asks again for each key after every update."
            return 0
        fi
    fi
    if [ -z "$found" ]; then
        signing_note="Friday isn't signed: this Mac has no valid signing certificate, so macOS asks again for each key after every update (docs/operations.md#signing-on-macos)."
        return 0
    fi
    if [ "$(teams_in "$found" | wc -l)" -gt 1 ]; then
        team="$(codesign -dv "$installed" 2>&1 | sed -n 's/^TeamIdentifier=//p')" || team=""
        if [ -n "$team" ] && teams_in "$found" | grep -qxF "$team"; then
            found="$(awk -v team="$team" '$2 == team' <<<"$found")"
        elif [ -t 0 ]; then
            echo "This Mac has signing certificates of several teams. To see whose they are:"
            echo "  security find-identity -v -p codesigning"
            awk '{ print "  " substr($1, 1, 8) "  valid until " $3 }' <<<"$found"
            read -r -p "Which one signs Friday? Type its first characters, or Enter for none: " answer
            [ -z "$answer" ] || found="$(awk -v start="$answer" 'index($1, toupper(start)) == 1' <<<"$found")"
            [ -n "$answer" ] && [ "$(teams_in "$found" | wc -l)" -eq 1 ] || found=""
        else
            found=""
        fi
        if [ -z "$found" ]; then
            signing_note="Friday isn't signed: there are certificates of several teams and none was chosen. Set FRIDAY_SIGN_WITH to the first characters of one (docs/operations.md#signing-on-macos)."
            return 0
        fi
    fi
    # Of one team's certificates, the one that lasts longest. Which one doesn't matter to macOS.
    read -r sign_hash sign_team last <<<"$(sort -k3 <<<"$found" | tail -1)"
    if [[ "$last" < "$(date -v+30d +%Y-%m-%d)" ]]; then
        signing_note="The certificate that signs Friday is valid until $last. Make a new one before then (docs/operations.md#signing-on-macos)."
    fi
}

# What macOS goes by: the team and not the certificate, so a renewed one counts as the same.
same_program() {
    echo "identifier \"$1\" and anchor apple generic and certificate leaf[subject.OU] = \"$sign_team\""
}

# sign_program IDENTIFIER PATH signs a program or an app that isn't in its place yet.
# check_signed tells the user if it didn't work.
sign_program() {
    [ -n "$sign_hash" ] || return 0
    codesign --force --timestamp=none --sign "$sign_hash" --identifier "$1" \
        -r="designated => $(same_program "$1")" "$2" >/dev/null 2>&1 && return 0
    # Apple silicon doesn't run a program with a broken signature.
    codesign --force --sign - "$2" >/dev/null 2>&1 || true
}

# check_signed IDENTIFIER PATH, for what was installed.
check_signed() {
    [ -n "$sign_hash" ] || return 0
    codesign --verify --strict -R="$(same_program "$1")" "$2" >/dev/null 2>&1 ||
        signing_note="Friday could not be signed, so macOS asks again for each key after this update. Is the login keychain unlocked? Run scripts/install.sh again to retry."
}
