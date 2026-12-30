export type Account = {
  id: string;
  name: string;
  provider: string;
};

type Origin =
  | { source: "fixture" }
  | {
      source: "catalogue";
      id: string;
      exchange: string;
      alias: string;
      security_type: string;
    }
  | { source: "custom"; id: string; exchange: string; security_type: string };

export type Instrument = {
  origin: Origin;
  ticker: string;
  name: string;
  currency: string;
  class: string;
  method: "face_value" | "quote";
};

export function instrumentId(i: Instrument) {
  return i.origin.source === "fixture" ? i.ticker : i.origin.id;
}

export function provenance(i: Instrument) {
  const origin = i.origin;
  if (origin.source === "fixture") return "Demo";
  if (origin.source === "custom")
    return origin.exchange ? "Custom · " + origin.exchange : "Custom";
  return origin.exchange;
}

export type Choice =
  | { source: "existing"; id: string }
  | { source: "catalogue"; exchange: string; alias: string }
  | {
      source: "custom";
      symbol: string;
      name: string;
      exchange: string;
      currency: string;
      security_type: string;
    };

type Portfolio = {
  accounts: Account[];
  instruments: Instrument[];
};

type Holding = {
  account_id: string;
  ticker: string;
  quantity: string;
};

type PriceObservation = {
  price: string;
  source: string;
  observed_on: string;
};

type FxObservation = {
  rate: string;
  source: string;
  observed_on: string;
};

export type Position = {
  position: Holding;
  account: Account;
  instrument: Instrument;
  price: PriceObservation | null;
  fx: FxObservation | null;
  value: string | null;
  warning: string | null;
};

export type Inventory = {
  index: number;
  revision: number;
  dates: string[];
  portfolio: Portfolio;
  custom: Instrument[];
  positions: Position[];
};

export type Action =
  | { action: "copy"; date: string }
  | { action: "add_account"; name: string; provider: string }
  | {
      action: "holding";
      account_id: string;
      selection: Choice;
      quantity: string;
      price?: string;
      editing: boolean;
    }
  | { action: "remove"; account_id: string; ticker: string };
