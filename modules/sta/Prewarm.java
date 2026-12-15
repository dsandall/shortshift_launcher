// Make RapidWright unpack its bundled data and fetch one part's device database into
// $HOME, so oracle runs need no network. RapidWright otherwise downloads
// devices/<family>/<die>_db.dat from data.rapidwright.io on every fresh HOME.
// Dockerfile.sta runs it for the xc7a50t (the default); Dockerfile.oracle-data for any
// other part, given as the argument.
import com.xilinx.rapidwright.design.Design;
import com.xilinx.rapidwright.design.Unisim;

public class Prewarm {
    public static void main(String[] args) {
        String part = args.length > 0 ? args[0] : "xc7a50tcpg236-1";
        Design d = new Design("prewarm", part);
        d.getUnisimCell(Unisim.FDRE);
        System.out.println("prewarm ok: " + d.getDevice().getName());
    }
}
