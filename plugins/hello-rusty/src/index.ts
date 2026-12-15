const profiles = new Map<string, { bio: string; name: string }>();

phoenix.discord.onResponse({ method: "GET", pathSuffix: "/profile" }, (res) => {
  const data = res.json<{
    user?: { id?: string; bio?: string; username?: string; global_name?: string | null };
    user_profile?: { bio?: string };
  }>();
  const userId = data?.user?.id;
  if (!userId) return;

  const bio = (data?.user_profile?.bio || data?.user?.bio || "").trim();
  const name = (data?.user?.global_name || data?.user?.username || "").trim();
  profiles.set(userId, { bio, name });
  tab.update?.(userId);
});

const tab = phoenix.ui.addProfileTab({
  title: "Bio",
  render: async (ctx) => {
    if (!ctx.userId) {
      return [{ type: "text", text: "No user ID available for this profile." }];
    }

    let profile = profiles.get(ctx.userId);

    if (profile === undefined) {
      try {
        const res = await phoenix.discord.get(`/users/${ctx.userId}/profile`);
        if (!res.ok) {
          return [{ type: "text", text: `Could not load profile (HTTP ${res.status}).` }];
        }
        const data = res.json<{
          user?: { bio?: string; username?: string; global_name?: string | null };
          user_profile?: { bio?: string };
        }>();
        const bio = (data?.user_profile?.bio || data?.user?.bio || "").trim();
        const name = (data?.user?.global_name || data?.user?.username || "").trim();
        profile = { bio, name };
        profiles.set(ctx.userId, profile);
      } catch (err) {
        return [{ type: "text", text: `Failed to read profile: ${String(err)}` }];
      }
    }

    const blocks: Phoenix.ProfileBlock[] = [];

    if (profile.bio) {
      blocks.push(
        { type: "text", title: "Bio", text: profile.bio },
        {
          type: "button",
          label: "Copy Bio",
          onPress: () => {
            phoenix.ui.copy(profile.bio);
            phoenix.ui.toast("Bio copied!");
          },
        },
      );
    } else {
      blocks.push({ type: "text", text: "This user has no bio." });
    }

    if (profile.name) {
      blocks.push({
        type: "button",
        label: "Copy Name",
        onPress: () => {
          phoenix.ui.copy(profile.name);
          phoenix.ui.toast("Name copied!");
        },
      });
    }

    return blocks;
  },
});