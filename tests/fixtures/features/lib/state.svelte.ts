type Store = { count: number };

export const store: Store = $state({ count: 0 });

export function bump(by: number = 1): void {
	store.count += by;
}
