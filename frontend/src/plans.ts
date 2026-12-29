// CPR OpenAI plan aliases, display names, and tiered prestige badge styling.
const aliases = new Map([
  ['team', 'business'], ['self_serve_business_usage_based', 'business'],
  ['self_serve_business_prolite', 'business premium'],
  ['business', 'enterprise'], ['ent26', 'enterprise'], ['hc', 'enterprise'],
  ['enterprise_cbp_usage_based', 'enterprise'], ['enterprise_cbp_automation', 'enterprise (automation)'],
  ['education', 'edu'], ['edu_plus', 'edu plus'], ['edu_pro', 'edu pro'],
  ['sci', 'academic researchers'], ['sci_plus', 'academic researchers plus'],
])

export type ProTierKey = 'pro100' | 'pro200' | 'pro500'

export function proTierKey(plan: string | null | undefined): ProTierKey | null {
  const raw = (plan || '').trim().toLowerCase().replace(/[\s_-]+/g, '')
  if (!raw) return null
  if (raw === 'promax' || raw === 'pro500' || raw.includes('pro500') || raw.includes('promax')) return 'pro500'
  if (raw === 'prolite' || raw === 'pro100' || raw.includes('pro100') || raw.includes('prolite')) return 'pro100'
  if (raw === 'pro' || raw === 'pro200' || raw === 'chatgptpro' || raw.includes('pro200')) return 'pro200'
  return null
}

export function planLabel(plan: string | null | undefined) {
  const key = plan?.trim().toLowerCase() || ''
  return aliases.get(key) ?? key
}

export function planDisplayName(plan: string | null | undefined): string {
  const tier = proTierKey(plan)
  if (tier === 'pro500') return 'Pro 500'
  if (tier === 'pro200') return 'Pro 200'
  if (tier === 'pro100') return 'Pro 100'
  const raw = (plan || '').trim()
  if (!raw || raw.toLowerCase() === 'unknown') return '未知'
  const lower = raw.toLowerCase()
  if (lower === 'plus') return 'Plus'
  if (lower === 'team') return 'Team'
  if (lower === 'go') return 'Go'
  if (lower === 'free') return 'Free'
  return raw
}

export function planTierClass(plan: string | null | undefined): string {
  const tier = proTierKey(plan)
  if (tier) return `plan-tier-${tier}`
  const lower = (plan || '').trim().toLowerCase()
  if (lower === 'plus') return 'plan-tier-plus'
  return ''
}

export function planSortRank(plan: string | null | undefined): string {
  const tier = proTierKey(plan)
  if (tier === 'pro500') return '01-pro500'
  if (tier === 'pro200') return '02-pro200'
  if (tier === 'pro100') return '03-pro100'
  const label = planLabel(plan)
  if (label === 'plus') return '04-plus'
  if (label === 'business' || label === 'enterprise' || label === 'team') return `05-${label}`
  if (label === 'go') return '06-go'
  if (label === 'free') return '07-free'
  return `99-${label || 'unknown'}`
}

const fallback = ['blue', 'green', 'cyan', 'orange']
export function planStyle(plan: string | null | undefined) {
  // Plus / Pro 100 / Pro 200 / Pro 500 use dedicated tiered prestige classes in style.css.
  if (proTierKey(plan) || planLabel(plan) === 'plus') return undefined
  const label = planLabel(plan)
  if (!label || label === 'unknown') return undefined
  let color: string
  switch (label) {
    case 'free': case 'go': case 'api': case 'academic researchers': case 'academic researchers plus':
      color = 'cyan'; break
    case 'plus': case 'enterprise': case 'enterprise (automation)':
      color = 'blue'; break
    case 'team': case 'business': case 'business premium':
      color = 'orange'; break
    case 'edu': case 'edu plus': case 'edu pro':
      color = 'green'; break
    default: {
      let hash = 0
      for (const c of label) hash += c.codePointAt(0)!
      color = fallback[hash % fallback.length]
    }
  }
  const base = `var(--z-color-${color}-container)`
  const strong = `var(--z-color-${color}-container-strong)`
  return {
    color: `var(--z-color-${color}-on-container)`,
    backgroundColor: label === 'plus' ? base : strong,
  }
}
