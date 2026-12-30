import { useState } from "react";
import type { ManagedProviderProfile } from "../../../../api/endpoints/harness";
import { ConfirmDialog } from "../../../../ui/Dialog";
import { NativeButton } from "../../../../ui/native";

export const KEY_NOTICE = "Saved as plain text in this profile’s auth.json. Anyone who can read the file can copy the key.";

export function HarnessKeyAction({ profile, action, disabled, onConfirm }: {
  profile: ManagedProviderProfile;
  action: "import_legacy" | "remove_legacy" | "revoke";
  disabled: boolean;
  onConfirm(): Promise<void>;
}) {
  const [pending, setPending] = useState<ManagedProviderProfile>();
  const importing = action === "import_legacy";
  const removingCopy = action === "remove_legacy";
  const label = importing ? "Import from Keychain" : removingCopy ? "Remove Keychain copy" : "Remove key";
  const title = importing ? `Import the ${profile.name} key from Keychain?`
    : removingCopy ? `Remove the ${profile.name} key from Keychain?` : `Remove the ${profile.name} key?`;
  return (
    <>
      <NativeButton size="sm" type="button" disabled={disabled} variant="ghost"
        aria-label={`${label} for ${profile.name}`} onClick={() => setPending(profile)}>
        {label}
      </NativeButton>
      {pending === profile && (
        <ConfirmDialog title={title} confirmLabel={importing ? "Import key" : label}
          tone={importing ? "primary" : "danger"} cancelFocus confirmDisabled={disabled}
          onClose={() => setPending(undefined)} onConfirm={onConfirm}>
          {importing ? (
            <>
              <p>Orbyn may ask for access. Importing won’t delete anything from Keychain.</p>
              <code className="oh-route-code">{profile.normalized_route}</code>
              <p>{KEY_NOTICE}</p>
            </>
          ) : removingCopy ? (
            <p>Orbyn will keep using the local key in this profile. Other apps using the Keychain copy may lose access.</p>
          ) : (
            <p>Runs using {profile.name} will need a new key. Your models and settings will stay saved.</p>
          )}
        </ConfirmDialog>
      )}
    </>
  );
}
