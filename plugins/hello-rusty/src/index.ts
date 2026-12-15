const bios = new Map<string, string>();

phoenix.discord.onResponse({ method: "GET", pathSuffix: "/profile" }, (res) => {
  const data = res.json<{
    user?: { id?: string; bio?: string };
    user_profile?: { bio?: string };
  }>();
  const userId = data?.user?.id;
  if (!userId) return;

  const bio = (data?.user_profile?.bio || data?.user?.bio || "").trim();
  bios.set(userId, bio);
  tab.update?.(userId);
});

const tab = phoenix.ui.addProfileTab({
  title: "Bio",
  render: async (ctx) => {
    if (!ctx.userId) {
      return [{ type: "text", text: "No user ID available for this profile." }];
    }

    let bio = bios.get(ctx.userId);

    if (bio === undefined) {
      try {
        const res = await phoenix.discord.get(`/users/${ctx.userId}/profile`);
        if (!res.ok) {
          return [{ type: "text", text: `Could not load bio (HTTP ${res.status}).` }];
        }
        const data = res.json<{
          user?: { bio?: string };
          user_profile?: { bio?: string };
        }>();
        bio = (data?.user_profile?.bio || data?.user?.bio || "").trim();
        bios.set(ctx.userId, bio);
      } catch (err) {
        return [{ type: "text", text: `Failed to read profile bio: ${String(err)}` }];
      }
    }

    if (!bio) {
      return [{ type: "text", text: "This user has no bio." }];
    }

    return [
      { type: "text", title: "Bio", text: bio },
      {
        type: "button",
        label: "Copy Bio",
        onPress: () => {
          phoenix.ui.copy(bio);
          phoenix.ui.toast("Bio copied!");
        },
      },
    ];
  },
});