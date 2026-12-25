export function startReveals(root: ParentNode = document) {
	const items = [...root.querySelectorAll<HTMLElement>('[data-reveal]')];
	items.forEach((el) => {
		el.querySelectorAll<HTMLElement>('[data-reveal-child]').forEach((child, i) => child.style.setProperty('--i', String(i)));
	});
	if (!('IntersectionObserver' in window)) {
		items.forEach((el) => el.classList.add('is-in'));
		return;
	}
	const io = new IntersectionObserver(
		(entries) => {
			for (const entry of entries) {
				if (!entry.isIntersecting) continue;
				entry.target.classList.add('is-in');
				io.unobserve(entry.target);
			}
		},
		{ threshold: 0.2, rootMargin: '0px 0px -6% 0px' },
	);
	items.forEach((el) => io.observe(el));
	document.documentElement.classList.add('gi-reveals');
}

export function onScrollProgress(el: HTMLElement, fn: (p: number) => void, { start = 1, end = 0.35 } = {}) {
	let queued = false;
	const update = () => {
		queued = false;
		const r = el.getBoundingClientRect();
		const vh = window.innerHeight || 1;
		const p = (start * vh - r.top) / ((start - end) * vh);
		fn(Math.min(1, Math.max(0, p)));
	};
	const queue = () => {
		if (queued) return;
		queued = true;
		requestAnimationFrame(update);
	};
	window.addEventListener('scroll', queue, { passive: true });
	window.addEventListener('resize', queue);
	update();
}
