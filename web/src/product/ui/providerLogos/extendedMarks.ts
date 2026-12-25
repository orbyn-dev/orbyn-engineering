import type { CoreProviderBrand } from "./coreMarks";
import { T3_BRAND_MARKS } from "./t3Marks";
import type { ProviderBrand, ProviderIconSpec } from "./types";
import { VENDOR_BRAND_MARKS } from "./vendorMarks";

export const EXTENDED_BRAND_MARKS: Record<Exclude<ProviderBrand, CoreProviderBrand>, ProviderIconSpec> = {
  ...T3_BRAND_MARKS,
  ...VENDOR_BRAND_MARKS,
};
