// Front door: the only module other features import from profiles.
export { ProfilesSettings, useEngineOptions } from "./ProfilesSettings";
export { ProfilePicker, forgetApplications, profileMenuItems, useProfilePicker, type ProfileMenuItemsOptions, type ThreadProfilePicker } from "./ProfilePicker";
export { profilesApi, setProfilesApi, useProfiles, useProfilesOffered } from "./api";
export { availabilityText, grantsFromFailure, grantsOf, grantText, plain, profileLine, usable } from "./model";
export type { ApplyProfileAnswer, ApplyBody, Profile, ProfileDraft, ProfileGrant, ProfilesApi } from "./contract";
