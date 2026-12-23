import { Smartphone } from "lucide-react";
import { Button } from "../../ui/controls";
import { SettingsFrame } from "./SettingsFrame";
import { unavailable } from "./Unavailable";
import type { PairingOffer } from "./types";

/** Trusted device after password confirmation. The new device never shows matching digits. */
export function PairPhone({ offer }: { offer: PairingOffer }) {
  return (
    <SettingsFrame active="Privacy & System" title="Devices">
      <section className="platform-card platform-pair" aria-labelledby="platform-pair-title">
        <div className="platform-pair-text">
          <h3 id="platform-pair-title">Pair a phone</h3>
          <p className="platform-lede">Type these six digits in Orbyn on the phone where you started signing in.</p>
          <output className="platform-digits" aria-label={`Sample digits ${offer.code}`}>{offer.code}</output>
          <p className="platform-hint">Cancel if you didn’t start this sign-in. Never share the digits with anyone.</p>
          <div className="platform-actions"><Button {...unavailable}>Cancel</Button></div>
        </div>
      </section>
      <h3 className="platform-subtitle">Signed in</h3>
      <ul className="platform-devices">
        {offer.devices.map((device) => (
          <li key={device.name}>
            <Smartphone size={16} aria-hidden />
            <span>{device.name}</span>
            <span className="platform-hint">{device.detail}</span>
            <Button tone="quiet" small {...unavailable}>
              Remove
            </Button>
          </li>
        ))}
      </ul>
    </SettingsFrame>
  );
}
