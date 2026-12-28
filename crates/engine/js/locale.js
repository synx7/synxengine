// QuickJS has no Intl. Pieces only call toLocaleString("en-US") on numbers.
Number.prototype.toLocaleString = function () {
  const [whole, part] = String(Math.round(Math.abs(this) * 1000) / 1000).split(".");
  const grouped = whole.replace(/\B(?=(\d{3})+$)/g, ",");
  return (this < 0 ? "-" : "") + grouped + (part ? "." + part : "");
};
