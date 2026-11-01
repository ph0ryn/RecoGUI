export function dayGroup(isoDate: string): string {
  const value = new Date(isoDate);
  const today = new Date();
  const yesterday = new Date(today);

  yesterday.setDate(today.getDate() - 1);

  if (value.toDateString() === today.toDateString()) {
    return "今日";
  }

  if (value.toDateString() === yesterday.toDateString()) {
    return "昨日";
  }

  return new Intl.DateTimeFormat("ja-JP", { day: "numeric", month: "long" }).format(value);
}
